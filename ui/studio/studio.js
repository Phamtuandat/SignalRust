'use strict';

const byId = (id) => document.getElementById(id);
const entryToken = location.hash.slice(1);
if (entryToken) {
  sessionStorage.setItem('signalrust-token', entryToken);
  history.replaceState(null, '', '/');
}
const token = entryToken || sessionStorage.getItem('signalrust-token') || '';
const model = { profiles: [], status: null, config: '', configuration: null, project: null, effects: [], selected: null, parameters: {}, previewId: 0, previewUrl: '', layout: null };
const layoutNames = { 'layouts/cmk75.json': 'CMK75 only', 'layouts/msi-b760m.json': 'MSI motherboard only', 'layouts/msi-cmk75.json': 'MSI motherboard + CMK75' };
let pendingOutput = '';
let projectRequest = 0;
let captureMonitorId = null;
let playIntent = 0;

async function api(path, value) {
  const headers = { 'X-SignalRust-Token': token };
  const request = { headers };
  if (value !== undefined) {
    headers['Content-Type'] = 'application/json';
    request.method = 'POST';
    request.body = JSON.stringify(value);
  }
  const response = await fetch('/api/' + path, request);
  if (!response.ok) {
    const message = await response.json().catch(() => ({}));
    throw new Error(message.error || 'SignalRust could not complete the request.');
  }
  return response.headers.get('Content-Type') === 'image/png' ? response.blob() : response.json();
}

function edit(path, value) {
  return api(path, { config: model.config, value });
}

function node(tag, className, text) {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text !== undefined) element.textContent = text;
  return element;
}

function notice(message = '') {
  byId('notice').textContent = message;
  byId('notice').hidden = !message;
}

function updateStatus(status) {
  model.status = status;
  const state = status.playback || 'stopped';
  const word = { stopped: 'Stopped', starting: 'Starting lighting', playing: 'Lighting active', stopping: 'Restoring lighting' };
  byId('playback-dot').className = `playback-dot ${state}`;
  byId('playback-status').textContent = word[state] || state;
  byId('playback-status').title = status.message || '';
  byId('start').hidden = state !== 'stopped';
  byId('start').disabled = !model.project?.selectedLayout;
  byId('stop').hidden = state === 'stopped';
  byId('stop').disabled = state !== 'playing' && state !== 'starting';
  byId('test-output').disabled = state !== 'stopped' || !model.project?.selectedLayout?.device;
  if (pendingOutput && state === 'playing') {
    notice(status.warning || `Lighting active on ${pendingOutput}.`);
    pendingOutput = '';
  } else if (pendingOutput && state === 'stopped' && status.message) {
    notice(status.message);
    pendingOutput = '';
  }
  byId('profile').disabled = state !== 'stopped' || !model.profiles.length;
  byId('connection').textContent = 'Local session connected';
  document.querySelector('.connection-dot').classList.add('live');
  if (status.preferences) {
    byId('preferences').hidden = false;
    byId('no-preferences').hidden = true;
    byId('minimize').checked = status.preferences.minimize_on_close;
    byId('startup').checked = status.preferences.start_with_windows;
  } else {
    byId('preferences').hidden = true;
    byId('no-preferences').hidden = false;
  }
}

function selectOptions(element, choices, selected) {
  const options = choices.map(({ key, label }) => {
    const option = node('option', '', label);
    option.value = key;
    return option;
  });
  element.replaceChildren(...options);
  if (selected !== undefined) element.value = selected;
}

function activeLayoutName(layout) {
  const count = layout.displays?.length || 0;
  const lcd = `${count} LCD${count === 1 ? '' : 's'}`;
  if (!layout.device) return lcd;
  const device = layout.device === 'msi' ? 'MSI motherboard' : layout.device === 'keyboard' ? 'CMK75' : 'Corsair Lighting Node Pro';
  const combined = layout.device !== 'keyboard' && layout.keyboard ? device + ' + CMK75' : device;
  return combined + (count ? ' + ' + lcd : combined === device ? ' only' : '');
}

function layoutLabel(name) {
  return layoutNames[name] || name.split('/').at(-1).replace(/^(studio-)|\.json$/g, '').replaceAll('-', ' ');
}

async function loadProject() {
  const request = ++projectRequest;
  const response = await api('project');
  if (request !== projectRequest) return;
  model.config = response.status.config;
  model.configuration = response.configuration || null;
  model.project = response.project || null;
  model.profiles = response.profiles;
  model.effects = [];
  const profiles = model.profiles.map(({ id, label }) => ({ key: id, label }));
  const active = model.profiles.find(({ path }) => path === response.status.config);
  if (!active) profiles.unshift({ key: '', label: 'Current custom profile' });
  selectOptions(byId('profile'), profiles, active?.id || '');
  byId('config-path').textContent = response.status.config;
  byId('sources').replaceChildren(...(model.project?.sources || []).map(path => node('li', '', path)));
  updateStatus(response.status);
  model.layout = null;
  loadConfiguration();
  if (response.error) {
    setEffect(null);
    renderLibrary();
    notice(response.error);
  } else {
    const choices = [{ key: '', label: `Current profile · ${activeLayoutName(model.project.selectedLayout)}` }, ...layoutChoices()];
    selectOptions(byId('layout-choice'), choices, '');
    byId('fps').value = model.project.fps;
    notice();
    try {
      const effects = await api('effects');
      if (request !== projectRequest) return;
      model.effects = effects;
      setEffect(model.effects.find(effect => effect.id === model.project.effect) || model.effects[0] || null);
    } catch (error) {
      if (request !== projectRequest) return;
      setEffect(null);
      notice(error.message);
    }
  }
  if (!byId('page-layout').hidden) {
    await loadLayout().catch(error => notice(error.message));
  }
}

function layoutChoices() {
  return Object.keys(model.configuration?.layouts || {}).map(key => ({ key, label: layoutLabel(key) }));
}

function loadConfiguration() {
  const configuration = model.configuration;
  const active = model.project?.layout;
  const layoutId = model.project?.layoutId || '';
  selectOptions(byId('active-layout'), [{ key: '', label: layoutId ? 'Choose a layout…' : 'Current profile layout' }, ...layoutChoices()], layoutId);
  byId('use-layout').disabled = !byId('active-layout').value;
  byId('export-layout').disabled = !active;
  byId('layout-path').textContent = active || '';
  editor.hidden = !active;
  byId('source-list').replaceChildren();
  for (const source of configuration?.sources || ['']) addSource(source);
  byId('sources-submit').disabled = !configuration;
  byId('inputs-submit').disabled = !configuration;
  byId('screen-source').value = configuration?.screen?.source || '';
  byId('audio-source').value = configuration?.audio?.source || '';
  byId('monitor-index').value = configuration?.screen?.monitor ?? 0;
  captureMonitorId = configuration?.screen?.monitor_id || null;
  showCaptureBinding();
  byId('screen-fps').value = configuration?.screen?.fps ?? 20;
  byId('screen-path').value = configuration?.screen?.path || '';
  byId('audio-path').value = configuration?.audio?.path || '';
  byId('input-help').textContent = configuration?.windows ? 'Profile defaults use the primary screen and system audio when effects need them.' : 'Live screen capture and system audio are available on Windows.';
  byId('scan-displays').disabled = !configuration?.windows;
  for (const [id, mode] of [['screen-source', 'desktop'], ['audio-source', 'loopback']]) {
    byId(id).querySelector(`[value="${mode}"]`).disabled = !configuration?.windows && byId(id).value !== mode;
  }
  updateInputFields();
  const layout = model.project?.selectedLayout;
  const output = configuration?.output;
  byId('output-submit').disabled = !layout?.device || !output;
  byId('primary-label').hidden = !layout?.device;
  byId('primary-endpoint').hidden = !layout?.device;
  renderOutputLayout();
  byId('primary-label').textContent = layout?.device === 'keyboard' ? 'Keyboard endpoint' : 'Primary endpoint';
  byId('primary-endpoint').value = output?.device ?? '';
  byId('keyboard-endpoint').value = output?.keyboard ?? '';
  byId('keyboard-output').hidden = !layout?.keyboard || layout?.device === 'keyboard';
  byId('msi-output').hidden = layout?.device !== 'msi';
  byId('msi-zones').checked = !!output?.zones;
  byId('corsair-output').hidden = layout?.device !== 'corsair';
  byId('corsair-arduino').checked = !!output?.arduino;
}

function renderOutputLayout() {
  const layout = model.project?.selectedLayout;
  byId('output-layout').textContent = layout ? activeLayoutName(layout) : 'Select a valid layout to configure output.';
  const counts = model.project?.ledCounts || [];
  const ports = layout?.device === 'msi' ? ['JARGB1', 'JARGB2', 'JRGB1'] : ['Channel 1', 'Channel 2'];
  const labels = ports.flatMap((port, index) => counts[index] ? [`${port} · ${counts[index]} ${counts[index] === 1 ? 'LED' : 'LEDs'}`] : []);
  if (layout?.keyboard) labels.push('CMK75 · 1 zone');
  if (layout?.displays?.length) labels.push(`${layout.displays.length} LCD output${layout.displays.length === 1 ? '' : 's'}`);
  byId('led-counts').textContent = labels.join(' / ');
}

function swatch(effect) {
  if (effect.screen) return 'screen';
  if (effect.audio) return 'audio';
  return ['rainbow', 'neon', 'side', 'solid'].find(word => effect.id.toLowerCase().includes(word)) || '';
}

function renderLibrary() {
  const term = byId('filter').value.trim().toLowerCase();
  const category = byId('effect-kind').value;
  const visible = model.effects.filter(effect => {
    const type = effect.blocked ? 'blocked' : effect.screen ? 'screen' : effect.audio ? 'audio' : 'canvas';
    return (!category || category === type) && `${effect.title} ${effect.id}`.toLowerCase().includes(term);
  });
  byId('effect-count').textContent = term ? `${visible.length} of ${model.effects.length} effects` : `${model.effects.length} local effects`;
  const cards = visible.map(effect => {
    const button = node('button', 'effect-card');
    button.setAttribute('aria-pressed', effect.id === model.selected?.id);
    const info = node('span', 'effect-info');
    const type = effect.blocked ? 'Requires SignalRGB host' : effect.screen ? 'Screen reactive' : effect.audio ? 'Audio reactive' : 'Canvas effect';
    info.append(node('strong', '', effect.title), node('small', '', type));
    button.append(node('span', `swatch ${swatch(effect)}`), info);
    button.addEventListener('click', () => setEffect(effect));
    return button;
  });
  if (!cards.length) cards.push(node('p', 'empty', 'No matching effects.'));
  byId('effect-list').replaceChildren(...cards);
}

function setEffect(effect) {
  model.selected = effect;
  model.parameters = { ...(effect?.defaults || {}) };
  if (effect && effect.id === model.project?.effect) Object.assign(model.parameters, model.project.parameters);
  byId('preview-title').textContent = effect?.title || 'Lighting canvas';
  byId('preview-description').textContent = effect?.description || '';
  byId('parameter-summary').textContent = effect?.source ? String(effect.source).split(/[\\/]/).at(-1) : 'Select an effect to customize it.';
  const disabled = !effect || effect.blocked || !model.project;
  for (const id of ['preview', 'save', 'apply', 'layout-choice']) byId(id).disabled = disabled;
  byId('reset-parameters').disabled = disabled || !effect.controls.length;
  renderParameters();
  renderLibrary();
  showPreviewMessage(effect?.error || (effect?.blocked ? 'This effect requires an unsupported SignalRGB feature.' : 'Render the effect to see its lighting preview.'));
  if (!disabled && !effect.screen && !effect.audio) renderPreview();
}

function renderParameters() {
  byId('parameters').replaceChildren(...(model.selected?.controls || []).map(buildControl));
}

function buildControl(control) {
  const key = control.name;
  const wrapper = node('label', 'control');
  const caption = node('span', 'control-label');
  caption.append(node('span', '', control.label));
  let input = node('input');
  let read = () => input.value;
  const original = model.parameters[key];
  if (control.kind === 'combobox' && control.choices.length) {
    input = node('select');
    selectOptions(input, control.choices.map(choice => ({ key: choice, label: choice })), original);
  } else if (typeof original === 'boolean') {
    wrapper.classList.add('control-toggle');
    input.type = 'checkbox';
    input.checked = original;
    read = () => input.checked;
  } else if (typeof original === 'number') {
    input.type = control.min !== null && control.max !== null ? 'range' : 'number';
    if (control.min !== null) input.min = control.min;
    if (control.max !== null) input.max = control.max;
    input.step = Number.isInteger(original) ? '1' : 'any';
    input.value = original;
    const output = node('output', '', original);
    if (input.type === 'range') caption.append(output);
    read = () => {
      output.value = input.value;
      return Number(input.value);
    };
  } else {
    input.type = control.kind === 'color' && /^#[0-9a-f]{6}$/i.test(original) ? 'color' : 'text';
    input.value = original ?? '';
  }
  input.addEventListener('input', () => { model.parameters[key] = read(); });
  wrapper.append(caption, input);
  return wrapper;
}

function draft() {
  return { effect: model.selected.id, fps: Number(byId('fps').value), layout: byId('layout-choice').value || null, parameters: model.parameters };
}

function showPreviewMessage(message) {
  model.previewId++;
  const img = byId('preview-image');
  img.hidden = true;
  if (model.previewUrl) URL.revokeObjectURL(model.previewUrl);
  model.previewUrl = '';
  byId('download-preview').disabled = true;
  byId('preview-placeholder').textContent = message;
  byId('preview-placeholder').hidden = false;
}

async function renderPreview() {
  showPreviewMessage('Rendering preview…');
  const id = model.previewId;
  try {
    const image = await api('preview', draft());
    if (model.previewId !== id) return;
    model.previewUrl = URL.createObjectURL(image);
    byId('preview-image').src = model.previewUrl;
    byId('preview-image').hidden = false;
    byId('preview-placeholder').hidden = true;
    byId('download-preview').disabled = false;
  } catch (error) {
    if (model.previewId === id) showPreviewMessage(error.message);
  }
}

async function save(play) {
  const intent = play ? ++playIntent : null;
  const config = model.config;
  const value = draft();
  const selected = byId('layout-choice').selectedOptions[0];
  const output = value.layout ? selected.textContent : activeLayoutName(model.project.selectedLayout);
  await edit('playback', value);
  if (config !== model.config) return;
  model.project.effect = value.effect;
  model.project.fps = value.fps;
  model.project.parameters = { ...value.parameters };
  if (value.layout) {
    const active = await api('layout');
    model.project.selectedLayout = active.layout;
    model.project.layout = active.file;
    model.project.layoutId = value.layout;
    model.project.ledCounts = active.ledCounts;
    byId('layout-choice').options[0].textContent = `Current profile · ${activeLayoutName(active.layout)}`;
    model.layout = null;
    loadConfiguration();
  }
  if (!play || intent !== playIntent) {
    notice('Playback settings saved.');
    return;
  }
  await start(output);
}

async function start(output) {
  const intent = ++playIntent;
  notice(`Starting lighting for ${output}…`);
  try {
    const status = await api('start', {});
    if (intent !== playIntent) return;
    pendingOutput = output;
    updateStatus(status);
  } catch (error) {
    pendingOutput = '';
    throw error;
  }
}

async function scan() {
  const list = byId('device-list');
  list.replaceChildren(node('p', 'empty', 'Scanning USB HID endpoints…'));
  const devices = await api('devices');
  list.replaceChildren(...devices.map(device => {
    const card = node('article', 'device-card');
    card.append(node('h2', '', device.name), node('p', '', `USB ${device.usb} · Interface ${device.interface}`), node('p', '', `Endpoint ${device.index}`));
    if (device.family === 'msi') {
      const probe = node('button', 'secondary', 'Read MSI reports');
      const result = node('p', 'path');
      probe.onclick = async () => {
        probe.disabled = true;
        result.textContent = 'Reading controller…';
        try {
          const report = await api('probe-msi', device.index);
          result.textContent = `Settings ${report.settings_bytes} bytes · Direct ${report.direct_bytes} bytes · ARGB output ${report.argb_output_bytes} bytes. ${report.per_led_descriptor ? 'Per-LED ARGB descriptor detected. JRGB1 is a single zone.' : 'One color per header.'}`;
        } catch (error) {
          result.textContent = error.message;
        } finally {
          probe.disabled = false;
        }
      };
      card.append(probe, result);
    }
    return card;
  }));
  if (!devices.length) list.replaceChildren(node('p', 'empty', 'No supported USB lighting devices detected.'));
}

async function loadDiagnostics() {
  const report = await api('diagnostics');
  byId('playback-log').textContent = report.output || 'No playback output.';
  byId('playback-errors').textContent = report.errors || 'No playback errors.';
}

function addSource(path = '') {
  const row = node('div', 'source-row');
  const field = node('input');
  field.type = 'text';
  field.required = true;
  field.value = path;
  field.placeholder = 'Path to Effects folder or .nupkg';
  field.setAttribute('aria-label', 'Effect source path');
  const actions = node('div', 'actions');
  for (const [label, title, move] of [
    ['↑', 'Move source up', () => row.previousElementSibling?.before(row)],
    ['↓', 'Move source down', () => row.nextElementSibling?.after(row)],
    ['Remove', 'Remove source', () => row.remove()]
  ]) {
    const button = node('button', 'secondary', label);
    button.type = 'button';
    button.setAttribute('aria-label', title);
    button.onclick = move;
    actions.append(button);
  }
  row.append(field, actions);
  byId('source-list').append(row);
  return field;
}

function updateInputFields() {
  const screen = byId('screen-source').value;
  const audio = byId('audio-source').value;
  byId('screen-desktop').hidden = screen !== 'desktop';
  byId('screen-image').hidden = screen !== 'image';
  byId('audio-wav').hidden = audio !== 'wav';
  for (const id of ['monitor-index', 'screen-fps']) byId(id).disabled = screen !== 'desktop';
  byId('screen-path').disabled = screen !== 'image';
  byId('audio-path').disabled = audio !== 'wav';
}

async function scanDisplays() {
  const displays = await api('displays');
  const saved = captureMonitorId && displays.find(display => display.id?.toLowerCase() === captureMonitorId.toLowerCase());
  if (saved) {
    byId('monitor-index').value = saved.index;
    showCaptureBinding(saved.name);
  } else if (captureMonitorId) {
    byId('monitor-binding').textContent = 'Saved display is disconnected. Choose a connected display to change the source.';
  }
  const buttons = displays.map(display => {
    const label = `Display ${display.index} · ${display.name} · ${display.width} × ${display.height}${display.primary ? ' · Primary' : ''}`;
    const button = node('button', 'secondary', label);
    button.type = 'button';
    button.onclick = () => {
      captureMonitorId = display.id || null;
      byId('monitor-index').value = display.index;
      showCaptureBinding(display.name);
    };
    return button;
  });
  byId('display-list').replaceChildren(...(buttons.length ? buttons : [node('p', '', 'No displays detected.')]));
}

function showCaptureBinding(name) {
  byId('monitor-binding').textContent = captureMonitorId
    ? name ? `Pinned to ${name}.` : 'Pinned to the saved display.'
    : 'Find displays to pin capture to a display even if Windows changes its order.';
}

function download(url, name) {
  const link = node('a');
  link.href = url;
  link.download = name;
  link.click();
}

function exportText(contents, type, name) {
  const url = URL.createObjectURL(new Blob([contents], { type }));
  download(url, name);
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

async function readImport(id, max) {
  const file = byId(id).files[0];
  if (!file) return null;
  if (file.size > max) throw new Error(`${file.name} exceeds ${max / 1024} KiB.`);
  return file.text();
}

function slug(id) {
  return byId(id).value.trim().toLowerCase().replace(/\s+/g, '-');
}

const editor = byId('layout-editor');
function sendLayout() {
  if (model.layout) editor.contentWindow?.postMessage({ type: 'signalrust-layout', layout: model.layout.layout }, location.origin);
}

async function sendDisplays(reportEmpty = false) {
  try {
    const displays = await api('lcd-targets');
    const message = reportEmpty && !displays.length ? 'Chưa phát hiện màn Windows hoặc LCD USB tương thích.' : '';
    editor.contentWindow?.postMessage({ type:'signalrust-displays', displays, message }, location.origin);
  } catch (error) {
    editor.contentWindow?.postMessage({ type:'signalrust-layout-result', message:error.message }, location.origin);
  }
}

async function loadLayout() {
  model.layout = await api('layout');
  editor.hidden = false;
  byId('layout-path').textContent = model.layout.file;
  byId('export-layout').disabled = false;
  if (!editor.hasAttribute('src')) editor.src = '/layout-editor';
  else { sendLayout(); await sendDisplays(); }
}
window.addEventListener('message', async (event) => {
  if (event.origin !== location.origin || event.source !== editor.contentWindow) return;
  if (event.data?.type === 'signalrust-layout-ready') { sendLayout(); await sendDisplays(); }
  if (event.data?.type === 'signalrust-scan-displays') await sendDisplays(true);
  if (event.data?.type === 'signalrust-editor-size' && Number.isFinite(event.data.height)) {
    editor.style.height = `${Math.max(735, Math.min(2400,event.data.height))}px`;
  }
  if (event.data?.type === 'signalrust-preview-layout-effect') {
    const { layout, generation } = event.data;
    try {
      const frame = await edit('layout-preview', layout);
      editor.contentWindow.postMessage({type:'signalrust-layout-preview', generation, frame},location.origin);
    } catch (error) {
      editor.contentWindow.postMessage({type:'signalrust-layout-preview', generation, error:error.message},location.origin);
    }
  }
  if (event.data?.type === 'signalrust-save-layout' && model.layout) {
    let message;
    try {
      await api('layout', { file: model.layout.file, layout: event.data.layout });
      const saved = await api('layout');
      if (model.project) {
        model.project.selectedLayout = saved.layout;
        model.project.ledCounts = saved.ledCounts;
        byId('layout-choice').options[0].textContent = `Current profile · ${activeLayoutName(saved.layout)}`;
        loadConfiguration();
        updateStatus(model.status);
      } else {
        await loadProject();
      }
      message = 'Layout saved. Apply the effect again to use the new placement.';
      notice(message);
    } catch (error) { message = error.message; }
    editor.contentWindow.postMessage({ type: 'signalrust-layout-result', message }, location.origin);
  }
});

for (const button of document.querySelectorAll('[data-page]')) {
  button.addEventListener('click', () => {
    for (const tab of document.querySelectorAll('[data-page]')) {
      if (tab === button) tab.setAttribute('aria-current', 'page');
      else tab.removeAttribute('aria-current');
      byId(`page-${tab.dataset.page}`).hidden = tab !== button;
    }
    byId('page-label').textContent = button.dataset.page.replace(/^./, char => char.toUpperCase());
    notice();
    if (button.dataset.page === 'devices') Promise.all([scan(), loadDiagnostics()]).catch(error => notice(error.message));
    if (button.dataset.page === 'layout' && !model.layout) loadLayout().catch(error => notice(error.message));
  });
}

const run = (operation) => () => Promise.resolve().then(operation).catch(error => notice(error.message));
const submit = (operation) => (event) => {
  event.preventDefault();
  const button = event.submitter;
  if (button) button.disabled = true;
  Promise.resolve().then(operation).catch(error => notice(error.message)).finally(() => {
    if (button) button.disabled = false;
  });
};
byId('filter').oninput = renderLibrary;
byId('effect-kind').onchange = renderLibrary;
byId('reload').onclick = run(loadProject);
byId('preview').onclick = renderPreview;
byId('download-preview').onclick = () => download(model.previewUrl, 'signalrust-preview.png');
byId('reset-parameters').onclick = () => {
  model.parameters = { ...model.selected.defaults };
  renderParameters();
  showPreviewMessage('Render the effect to preview its default parameters.');
};
byId('save').onclick = run(() => save(false));
byId('apply').onclick = run(() => save(true));
byId('start').onclick = run(() => start(activeLayoutName(model.project.selectedLayout)));
byId('stop').onclick = run(async () => {
  playIntent++;
  pendingOutput = '';
  updateStatus(await api('stop', {}));
});
byId('reload-layout').onclick = run(loadLayout);
byId('scan-devices').onclick = run(scan);
byId('reload-diagnostics').onclick = run(loadDiagnostics);
byId('test-output').onclick = run(async () => {
  const hex = byId('test-color').value.slice(1);
  const color = [0, 2, 4].map(index => parseInt(hex.slice(index, index + 2), 16));
  const status = await edit('output-test', color);
  updateStatus(status);
  notice(status.message);
});
byId('profile').onchange = run(async () => {
  try {
    await api('profile', byId('profile').value);
  } finally {
    await loadProject();
  }
});
byId('reload-profile').onclick = run(loadProject);
byId('export-profile').onclick = run(async () => {
  const file = await api('profile-export');
  exportText(file.contents, 'application/toml', file.name);
});
byId('create-profile').onsubmit = submit(async () => {
  const name = slug('profile-name');
  const contents = await readImport('profile-file', 64 * 1024);
  await edit('profile-create', { name, contents });
  byId('create-profile').reset();
  await loadProject();
  notice(`Profile saved. Select “${name.replaceAll('-', ' ')}” to use it.`);
});
byId('add-source').onclick = () => addSource().focus();
byId('add-installed').onclick = () => {
  const fields = [...document.querySelectorAll('#source-list input')];
  const field = fields.find(input => input.value === 'installed') || fields.find(input => input.value === '') || addSource();
  field.value = 'installed';
  field.focus();
};
byId('save-sources').onsubmit = submit(async () => {
  const sources = [...document.querySelectorAll('#source-list input')].map(input => input.value.trim()).filter(Boolean);
  await edit('sources', sources);
  await loadProject();
  if (model.effects.length) notice('Effect sources saved. Use Apply & play to start lighting with the updated library.');
});
byId('active-layout').onchange = () => { byId('use-layout').disabled = !byId('active-layout').value; };
byId('use-layout').onclick = run(async () => {
  await edit('layout-select', byId('active-layout').value);
  await loadProject();
  notice('Layout selected. Apply & play uses the new placement.');
});
byId('export-layout').onclick = run(async () => {
  const { file, layout } = await api('layout');
  exportText(JSON.stringify(layout, null, 2) + '\n', 'application/json', file.split(/[\\/]/).at(-1));
});
byId('create-layout').onsubmit = submit(async () => {
  const name = slug('layout-name');
  const text = await readImport('layout-file', 256 * 1024);
  const { id } = await edit('layout-create', { name, contents: text === null ? null : JSON.parse(text) });
  byId('create-layout').reset();
  await loadProject();
  byId('active-layout').value = id;
  byId('use-layout').disabled = false;
  notice('Layout saved. Select Use layout to activate it for this profile.');
});
for (const id of ['screen-source', 'audio-source']) byId(id).onchange = updateInputFields;
byId('scan-displays').onclick = run(scanDisplays);
byId('monitor-index').oninput = () => { captureMonitorId = null; showCaptureBinding(); };
byId('save-inputs').onsubmit = submit(async () => {
  const screen = {
    desktop: { source: 'desktop', monitor: Number(byId('monitor-index').value), monitor_id: captureMonitorId, fps: Number(byId('screen-fps').value) },
    image: { source: 'image', path: byId('screen-path').value }
  }[byId('screen-source').value] || null;
  const audio = {
    loopback: { source: 'loopback' },
    wav: { source: 'wav', path: byId('audio-path').value }
  }[byId('audio-source').value] || null;
  await edit('inputs', { screen, audio });
  notice('Inputs saved. Render a preview or apply the effect to use the new sources.');
});
byId('save-output').onsubmit = submit(async () => {
  const endpoint = id => byId(id).value === '' ? null : Number(byId(id).value);
  await edit('output', {
    device: endpoint('primary-endpoint'),
    keyboard: endpoint('keyboard-endpoint'),
    zones: byId('msi-zones').checked,
    arduino: byId('corsair-arduino').checked
  });
  notice('Output saved. Apply the effect to use the new device settings.');
});
for (const id of ['minimize', 'startup']) {
  byId(id).onchange = run(async () => {
    const preferences = { minimize_on_close: byId('minimize').checked, start_with_windows: byId('startup').checked };
    updateStatus(await api('preferences', preferences));
    notice('Windows tray settings saved.');
  });
}

loadProject().catch(error => notice(error.message));
setInterval(async () => {
  try {
    const previous = model.status;
    const status = await api('status');
    updateStatus(status);
    if (previous?.config && previous.config !== status.config) await loadProject();
    else if (previous?.warning !== status.warning && status.warning) notice(status.warning);
    else if (previous?.message !== status.message && status.message && status.playback === 'stopped') {
      notice(status.message);
      if (!byId('page-devices').hidden) await loadDiagnostics().catch(() => {});
    }
  } catch {
    byId('connection').textContent = 'SignalRust is disconnected';
    document.querySelector('.connection-dot').classList.remove('live');
  }
}, 2500);
