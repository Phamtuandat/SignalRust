use hidapi::HidDevice;
use std::io;

#[derive(Clone, Copy, Default)]
struct Globals {
    id: u8,
    size: u32,
    count: u32,
}

pub struct ReportSizes {
    pub settings: usize,
    pub colors: usize,
    pub gen2_output: usize,
    pub max_feature: usize,
    pub unnumbered_feature: usize,
}

impl ReportSizes {
    pub fn read(device: &HidDevice) -> io::Result<Self> {
        let mut descriptor = [0; 4096];
        let len = device
            .get_report_descriptor(&mut descriptor)
            .map_err(io::Error::other)?;
        if len == descriptor.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "HID descriptor was truncated",
            ));
        }
        Self::parse(&descriptor[..len]).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "invalid HID report descriptor")
        })
    }

    fn parse(mut bytes: &[u8]) -> Option<Self> {
        let mut globals = Globals::default();
        let mut stack = Vec::new();
        let mut feature_bits = [0u32; 256];
        let mut gen2_bits = 0u32;
        while let Some((&header, rest)) = bytes.split_first() {
            if header == 0xfe {
                let len = *rest.first()? as usize;
                bytes = rest.get(len + 2..)?;
                continue;
            }
            let len = if header & 3 == 3 {
                4
            } else {
                (header & 3) as usize
            };
            let (payload, next) = rest.split_at_checked(len)?;
            bytes = next;
            let mut value = [0; 4];
            value[..len].copy_from_slice(payload);
            let value = u32::from_le_bytes(value);
            match header & 0xfc {
                0x74 => globals.size = value,
                0x84 => globals.id = u8::try_from(value).ok()?,
                0x94 => globals.count = value,
                0xa4 => stack.push(globals),
                0xb4 => globals = stack.pop()?,
                0xb0 => {
                    let bits = &mut feature_bits[globals.id as usize];
                    *bits = bits.checked_add(globals.size.checked_mul(globals.count)?)?;
                }
                0x90 if globals.id == 1 => {
                    gen2_bits = gen2_bits.checked_add(globals.size.checked_mul(globals.count)?)?;
                }
                _ => {}
            }
        }
        let report_len = |bits: u32| {
            if bits == 0 {
                0
            } else {
                bits.div_ceil(8) as usize + 1
            }
        };
        Some(Self {
            settings: report_len(feature_bits[0x52]),
            colors: report_len(feature_bits[0x53]),
            gen2_output: report_len(gen2_bits),
            max_feature: feature_bits.into_iter().map(report_len).max()?,
            unnumbered_feature: report_len(feature_bits[0]),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_feature_reports_by_id_and_output_separately() {
        let descriptor = [
            0x75, 8, 0x85, 0x52, 0x95, 184, 0xb1, 2, 0xa4, 0x85, 0x53, 0x96, 0xd4, 0x02, 0xb1, 2,
            0xb4, 0x85, 1, 0x95, 63, 0x91, 2,
        ];
        let sizes = ReportSizes::parse(&descriptor).unwrap();
        assert_eq!(
            (
                sizes.settings,
                sizes.colors,
                sizes.gen2_output,
                sizes.max_feature
            ),
            (185, 725, 64, 725)
        );
        assert!(ReportSizes::parse(&[0x96, 0x00]).is_none());
    }
}
