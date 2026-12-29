# SignalRust

SignalRust điều khiển ánh sáng qua USB HID và dùng canvas 2D để lấy màu theo vị trí từng LED. Bản hiện tại hỗ trợ MSI Mystic Light MS-7D99, Corsair Lighting Node Pro và bàn phím FL-Esports CMK75 qua USB có dây. [Cách SignalRGB dùng layout](https://docs.signalrgb.com/guides/device-configuration/about-layouts/)

## Phát tài nguyên SignalRGB từ `config.toml`

Tệp [`config.toml`](config.toml) chọn nguồn hiệu ứng, layout, FPS và tham số. SignalRust đọc các tệp cục bộ trực tiếp và chạy hiệu ứng tương thích ngay cả khi SignalRGB đã tắt. Giải nén gói Windows x64 rồi mở PowerShell ở thư mục vừa giải nén. Gói dùng `source = "installed"` để tìm thư mục `Effects` của phiên bản cài đặt mới nhất trong `%LOCALAPPDATA%\VortxEngine`, sau đó tìm thêm `WhirlwindFX\Effects` trong thư mục Documents của Windows. Khi chạy từ mã nguồn trên Windows, dùng [`config.windows.toml`](config.windows.toml). Tệp `config.toml` trong mã nguồn là mẫu đọc gói SignalRGB 2.5.86 ở đường dẫn cục bộ. [Tải SignalRust cho Windows x64](https://github.com/Phamtuandat/SignalRust/releases/latest) · [Vị trí tệp SignalRGB](https://docs.signalrgb.com/guides/installation-setup/file-locations/)

```toml
[signalrgb]
source = "installed"

[playback]
layout = "layouts/cmk75.json"
effect = "Static/Rainbow.html"
fps = 30

[playback.parameters]
speed = 50
vertical = false
```

```powershell
.\signalrust.exe resources --config config.toml
.\signalrust.exe resource-preview rainbow.png --config config.toml --frame 30
.\signalrust.exe play --config config.toml --dry-run --frames 90
.\signalrust.exe play --config config.toml --frames 90
```

Với thư viện đã sao lưu, đặt `source` thành đường dẫn thư mục `Effects` hoặc tệp `.nupkg`. Với nhiều thư viện, thay `source` bằng `sources`, ví dụ `sources = ["backup/WhirlwindFX/Effects", "installed", "resources"]`. Nguồn bị thiếu được báo và bỏ qua khi còn nguồn dùng được. Đường dẫn hiệu ứng được so khớp không phân biệt hoa thường và nguồn đứng trước được ưu tiên. Đường dẫn tương đối tính từ thư mục chứa TOML.

`resources` liệt kê đường dẫn hiệu ứng và nguồn sẽ được đọc. Lệnh thử khung đầu của hiệu ứng cục bộ với tham số mặc định và báo lỗi runtime nếu gặp. Hiệu ứng cần màn hình hoặc âm thanh được đánh dấu chưa thử cho đến khi chạy `resource-preview` hay `play` với nguồn đầu vào tương ứng. `resource-preview` xuất một khung hình thành PNG. `play` lấy mẫu màu ở các vị trí LED trong layout rồi gửi qua bộ điều khiển hiện có. Bỏ `--frames` để phát liên tục đến khi nhấn `Ctrl+C`. Có thể đặt `device`, `keyboard`, `zones` và `arduino` trong `[playback]` khi layout yêu cầu các tùy chọn tương ứng.

Runtime cục bộ chạy JavaScript nhúng của Lightscript HTML, lấy mặc định từ các thẻ `<meta>` và nhận giá trị ghi đè từ TOML. Canvas 2D hỗ trợ vẽ hình chữ nhật, màu CSS, alpha, biến đổi tọa độ và đổ ảnh RGBA của màn hình. Các script yêu cầu script ngoài hoặc API riêng chưa triển khai sẽ báo lỗi tương thích. [Cấu trúc Lightscript](https://docs.signalrgb.com/developer/lightscripts/it-s-a-webpage/) · [Tham số hiệu ứng](https://docs.signalrgb.com/developer/lightscripts/meta-tags-/)

Đã xác nhận cả năm hiệu ứng gốc trong gói `.nupkg` dựng được ảnh có màu, gồm `Rainbow`, `Neon Shift`, `Side To Side`, `Solid Color` và `Screen Ambience` khi có ảnh đầu vào. `Rainbow` cũng đã gửi được khung màu qua USB tới CMK75 trên Mac. Phép đo 1.000 khung hình Rainbow cho layout bàn phím trong chế độ mô phỏng cho RSS cực đại khoảng 10,4 MiB trên macOS ARM64.

### Đồng bộ màn hình và âm thanh

`config.screen.windows.toml` phát **Screen Ambience** từ bộ cài SignalRGB. Lệnh `monitors` liệt kê các màn hình để chọn `monitor` trong `[screen]`. Windows lấy ảnh ở 160×100 và cấp `engine.zone.imagedata` cho HD, hoặc chia lưới 28×20 và cấp HSL cho các chế độ còn lại. `screen.fps` đặt tốc độ lấy ảnh tối đa, mặc định là 20. Hiệu ứng dùng bộ lọc màu và phép làm mờ gần đúng của SignalRust. [Tài liệu Screen Capture](https://docs.signalrgb.com/guides/advanced-features/about-screen-capture/)

`config.audio.windows.toml` phát **Audio Spectrum** kèm theo gói, lấy âm thanh từ thiết bị phát mặc định qua WASAPI loopback. Lightscript nhận mức tín hiệu dBFS, độ rộng stereo, độ bằng phẳng phổ và 200 dải tần qua `engine.audio`. Mức tín hiệu đổi cả màu nền để thiết bị một vùng như CMK75 vẫn phản ứng với âm thanh. Đây là phép đo của SignalRust với thang phổ logarit. [Smart Tags của SignalRGB](https://docs.signalrgb.com/developer/lightscripts/meter-tags/)

```powershell
.\signalrust.exe monitors
.\signalrust.exe play --config config.screen.windows.toml --frames 90
.\signalrust.exe play --config config.audio.windows.toml --frames 120
```

Dùng `--dry-run` để dựng hiệu ứng qua đầu vào trực tiếp mà không cần gửi màu qua USB. Trên macOS hoặc khi muốn lặp lại một phép thử, dùng `config.screen.toml` với `[screen] source = "image"` và đường dẫn ảnh PNG. Với âm thanh, đổi `[audio]` thành `source = "wav"` và `path = "local-test.wav"` trong một bản sao của cấu hình audio. WAV chỉ được phân tích. Các tệp PNG và WAV tính đường dẫn từ vị trí tệp TOML.

Screen Ambience và Audio Spectrum đã được kiểm tra từ nguồn PNG/WAV sang ảnh preview trên macOS. Trong phép đo dựng 1.000 khung hình từ PNG với layout CMK75, RSS cực đại là 11,0 MiB cho Standard và 11,2 MiB cho HD trên macOS ARM64. Audio Spectrum đo 9,6 MiB khi dựng 100 khung hình từ WAV. Trên Windows 11 x64, GDI ghi nhận đúng ba vùng màu thử trên màn hình 2560×1440 và WASAPI loopback ghi nhận đúng tín hiệu thử 1 kHz. Phạm vi còn lại để thay thế SignalRGB gồm đọc thêm định dạng tài nguyên và preset cục bộ, mở rộng thiết bị, game meter/OCR, điều khiển quạt và LCD.

## Tệp sao lưu SignalRGB

Thư mục sao lưu `Documents\WhirlwindFX` có thể chứa bố trí thiết bị và hiệu ứng tùy chỉnh. SignalRust hiện dùng trực tiếp HTML trong thư mục `Effects`; vị trí LED và tham số phát được đặt bằng layout JSON và TOML của SignalRust. [Hướng dẫn sao lưu SignalRGB](https://docs.signalrgb.com/guides/installation-setup/backup-and-restore/)

## Bàn phím và layout phối hợp

Gói Windows x64 gồm `signalrust.exe`, trình chỉnh layout HTML và mẫu JSON cho bàn phím riêng hoặc bàn phím cùng bo MSI. Giải nén gói và mở `cmk75-layout.html` hoặc `desk-layout.html` trong trình duyệt. [Tải bản Windows x64](https://github.com/Phamtuandat/SignalRust/releases/latest)

```powershell
.\signalrust.exe keyboards
.\signalrust.exe keyboard-layout cmk75-tu-may.json
.\signalrust.exe canvas cmk75-tu-may.json 18C060 --frames 24
.\signalrust.exe canvas signalrust-layout.json rainbow --frames 90
```

`keyboards` hiển thị mã USB, mã model và trạng thái RGB đọc từ firmware. `keyboard-layout` chỉ tạo tệp mẫu khi nhận diện được CMK75 qua USB. Nếu có nhiều endpoint bàn phím, dùng `--device INDEX` với layout chỉ có bàn phím, hoặc `--keyboard INDEX` với layout kết hợp. `--device INDEX` của layout kết hợp dành cho MSI hoặc Corsair.

Trong trình chỉnh, dùng **Mở layout** để nạp tệp JSON. Kéo bàn phím, dùng nút tròn để xoay và nút vuông để đổi kích thước. Có thể nhập tọa độ tâm, chiều rộng và góc xoay, lật ngang, hoặc thêm CMK75 vào layout MSI/Corsair. Sau khi chỉnh, lưu JSON và chạy bằng `signalrust canvas`. Ví dụ phối hợp MSI và bàn phím là `layouts/msi-cmk75.json`.

CMK75 kết nối qua USB `3151:4015`, HID `FFFF:0002`, mã model `1086`. Mã model được đọc từ bàn phím để phân biệt với các mẫu ROYUAN dùng chung VID/PID. Hình bàn phím trong trình chỉnh thể hiện layout 81 phím và núm xoay. Kênh điều khiển từ plugin SignalRGB 2.5.86 cung cấp **một vùng RGB** lấy màu tại tâm bàn phím. Xoay và đổi kích thước thay đổi cách bố trí trên canvas, còn màu điều khiển vẫn là một mẫu tại tâm. [Thông số CMK75 của hãng](https://flesportsglobal.com/products/flesports-cmk75-tri-mode-mechanical-keyboard) · [Đối chiếu mã model](https://github.com/dniminenn/sharkfin/blob/master/docs/BOARDS.md)

Bản thử trên Mac nhận diện được đầu thu `3151:4011` và bàn phím có dây. Bàn phím chấp nhận phiên gửi màu 24 khung hình qua USB và trả lại cùng trạng thái cấu hình LED khi đọc trước và sau phiên. Đầu thu được liệt kê riêng. Điều khiển ánh sáng CMK75 dùng kết nối USB có dây.

## Nhận diện thiết bị và chạy canvas

Trên PowerShell, dùng `.\signalrust.exe list` và `.\signalrust.exe probe` để kiểm tra bo trước khi phát. Gói được biên dịch chéo bằng LLVM-MinGW cho Windows x64. [Tài liệu target Windows UCRT của Rust](https://dev-doc.rust-lang.org/stable/rustc/platform-support/windows-gnullvm.html)

```sh
cargo build --locked --release
cargo run --locked --release -- list
cargo run --locked --release -- probe
cargo run --locked --release -- preview layouts/msi-b760m.json rainbow msi-canvas.html
cargo run --locked --release -- canvas layouts/msi-b760m.json rainbow --dry-run
```

`list` liệt kê endpoint nhận diện được theo VID/PID và interface. `list --all` hiện thêm các thiết bị HID khác để đối chiếu. `probe` chỉ đọc descriptor và báo cáo thiết lập của MSI. Nếu có nhiều endpoint, lấy số sau `msi:` từ `list` và truyền `--device INDEX`.

Mở tệp HTML tạo bởi `preview` để xem hiệu ứng, kéo các điểm trên canvas, đổi số LED theo từng cổng và chỉnh độ sáng. Nút **Lưu layout JSON** xuất tệp cấu hình để chạy với lệnh `canvas`. Đặt số LED theo phần cứng thực tế trước khi chạy trên PC. Layout mẫu của MSI có hai dải 24 LED và độ sáng 35%.

```sh
# Chạy thử 90 khung hình rồi khôi phục thiết lập trước đó
cargo run --locked --release -- canvas signalrust-layout.json rainbow --frames 90

# Chạy liên tục cho đến khi nhấn Ctrl+C
cargo run --locked --release -- canvas signalrust-layout.json rainbow --fps 30

# Dùng một màu mẫu cho mỗi cổng MSI khi firmware chỉ chạy theo vùng
cargo run --locked --release -- canvas signalrust-layout.json rainbow --zones
```

Các điểm của mỗi `path` có tọa độ `[x, y]`, với gốc ở góc trên trái. SignalRust đặt các LED theo khoảng cách đều dọc đường đó, theo đúng thứ tự dây. Đảo các điểm để đổi hướng dải. `jargb1` và `jargb2` nhận tối đa 120 LED mỗi cổng theo plugin được phân tích. `jrgb1` nhận một màu cho cả cổng. Khi thiếu báo cáo HID hoặc truy vấn ARGB Gen2 hết thời gian chờ, chương trình hiển thị thông báo và dùng một màu cho mỗi cổng MSI. Với Corsair, dùng `"device": "corsair"` và các cổng `channel1`, `channel2`.

## Plugin đã chọn cho bo MSI

Máy Windows đã được kiểm kê với bo **MSI B760M GAMING PLUS WIFI DDR4 (MS-7D99)**. Bo có hai đầu `JARGB_V2` và một đầu `JRGB`. [Thông số MSI](https://www.msi.com/Motherboard/B760M-GAMING-PLUS-WIFI-DDR4/Specification) · [Hướng dẫn của MSI](https://download-2.msi.com/archive/mnu_exe/mb/B760MGAMINGPLUSWIFIDDR4_EN.pdf)

Chọn **MSI Mystic Light 185-byte** với VID/PID dự kiến `1462:7D99`. Tham chiếu là tệp `MSI_185Byte_Controller.js` trong thư mục `Plugins/Msi/185 Byte Motherboard Controller/` của gói SignalRGB 2.5.86. Mục `0x7D99` ở dòng 2161–2172 khai báo hai đầu ARGB V2 và một đầu RGB, khớp thông số bo. Plugin lấy danh sách PID từ bảng này và bổ sung tên bo qua WMI.

SHA-256 của plugin là `78763b91d38ab9c1410599fb6ee2bf227dcbdeb5a50a560bcca3026c508f69db`. Bộ điều khiển Rust kiểm tra đúng VID/PID `1462:7D99` và kích thước báo cáo HID trước khi gửi màu. Nó đọc lại thiết lập `0x52`, dùng cờ lưu bằng `0`, và khôi phục thiết lập đã đọc khi thoát bình thường hoặc nhấn `Ctrl+C`. Chế độ ARGB từng LED dựa trên luồng `0x53` trong plugin. Trên bo MSI B760M GAMING PLUS WIFI DDR4 thử nghiệm, firmware trả `01 5A` cho truy vấn Gen2 `01 80`. Sau khi nhận đúng phản hồi này, SignalRust đã chạy Rainbow ở chế độ từng LED. Đọc lại HID xác nhận 24 LED trên mỗi cổng trong lúc chạy và cả 185 byte cấu hình khớp với trước khi thử sau khi kết thúc. [Tham chiếu báo cáo 0x52 cho MS-7D99](https://github.com/stephenlzc/msi-mystic-light-web/blob/main/REQUIREMENTS.md)

## Chạy prototype Corsair

```sh
cargo build --locked --release
cargo run --locked --release -- list
cargo run --locked --release -- run 009bde 60 0
cargo run --locked --release -- run rainbow 60 30 --fps 30
```

Hai số sau hiệu ứng là số LED thực tế trên kênh 1 và kênh 2. Nhập `0` để bỏ qua một kênh. Prototype nhận từ 1 đến 204 LED tổng cộng. Đóng chương trình RGB đang điều khiển cùng thiết bị trước khi chạy. Nếu `list` hiện nhiều endpoint, chọn endpoint bằng `--device INDEX`. `Ctrl+C` đưa các kênh đang dùng về chế độ ánh sáng của firmware.

Với Arduino mô phỏng Lighting Node Pro, dùng `--arduino` để thêm lệnh bắt đầu gửi màu và chờ phản hồi sau mỗi gói. [Hướng dẫn Arduino của SignalRGB](https://docs.signalrgb.com/developer/diy-arduino/)

## Phân tích bộ cài

Bộ cài Windows được tải từ trang chính thức và lưu tại `artifacts/Install_SignalRgb.exe`. Kích thước là 324.057.800 byte, SHA-256 là `2937696a73a47877be99962b1d328ba1bd2a10a2a9aa61f78edcb4b39efc3027`. Mẫu được phân tích tĩnh theo quy trình của skill `reverse-engineering` công khai tại commit `c80130d`. [Trang tải SignalRGB](https://signalrgb.com/download/) · [Skill reverse-engineering](https://github.com/EncidXVII/claude-reverse-engineering-skill/blob/c80130dcb4ddbeb9f663352ff86ad72dd2d29c2a/skills/reverse-engineering/SKILL.md)

- Bộ cài là PE32 chứa ZIP Squirrel ở khoảng `[0x27a30, 0x134bb303)`. Gói ứng dụng trích ra ở `artifacts/unpacked/VortxEngine-2.5.86-full.nupkg` và vượt qua kiểm tra CRC của ZIP. `VortxEngine.nuspec` ghi phiên bản `2.5.86`.
- Gói chứa `SignalRgb.exe` x64, các thư viện Qt 6 và Qt WebEngine, cùng plugin thiết bị JavaScript. `Qt6WebEngineCore.dll` chiếm 206.933.192 byte **trên đĩa** sau giải nén. Số này mô tả kích thước thành phần, còn RAM của ứng dụng gốc cần đo khi chạy. [Tài liệu plugin SignalRGB](https://docs.signalrgb.com/developer/plugins/)
- Căn cứ cho giao thức là `lib/net45/Signal-x64/Plugins/Corsair/Legacy_Lighting_Controllers/Corsair_Lighting_Node_Pro.js` trong gói `.nupkg`, với ZIP local header tại `0x488dee3`. Dòng 2–3 và 49–51 xác định VID/PID `1b1c:0c0b` và các interface `-1`, `0`, `2`. Dòng 127–149 và 172–238 mô tả báo cáo HID 65 byte, lệnh chế độ `0x38`, gói màu `0x32` cho từng thành phần R/G/B với tối đa 50 LED, lệnh commit `0x33`, và lệnh `0x34` cho chế độ Arduino.

## Bộ nhớ và kiểm thử

Vòng dựng khung hình dùng lại bộ đệm màu và báo cáo HID, với tối đa 723 byte dữ liệu RGB dùng cho canvas MSI. Tọa độ và khoảng cách dọc đường LED được tính trước khi phát. Lệnh `bench` dựng 100.000 khung hình và 1.800.000 báo cáo cho cấu hình Corsair 204 LED. Dùng `--dry-run --frames 100000` để đo riêng ánh xạ canvas MSI mà không gửi dữ liệu qua USB.

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo check --locked --target x86_64-pc-windows-msvc
cargo build --locked --release
/usr/bin/time -l target/release/signalrust bench 100000
/usr/bin/time -l target/release/signalrust canvas layouts/msi-b760m.json rainbow --dry-run --frames 100000
```

Các bài kiểm thử bao phủ nhận dạng kích thước báo cáo HID, ánh xạ tọa độ theo chiều dài dải, thứ tự gói màu, giới hạn LED, chế độ Arduino và lỗi truyền. Canvas mẫu với 49 LED đạt RSS cực đại khoảng 6,7 MiB khi mô phỏng 100.000 khung hình trên macOS ARM64. Phép đo này chưa bao gồm HID. Để so sánh với SignalRGB, đo hai chương trình trên cùng máy Windows, thiết bị, số LED và hiệu ứng.
