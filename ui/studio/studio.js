'use strict';

const byId = (id) => document.getElementById(id);
const entryToken = location.hash.slice(1);
if (entryToken) {
  sessionStorage.setItem('signalrust-token', entryToken);
  history.replaceState(null, '', '/');
}
const token = entryToken || sessionStorage.getItem('signalrust-token') || '';
const model = { profiles: [], status: null, project: null, effects: [], selected: null, parameters: {}, previewId: 0, previewUrl: '', layout: null };
const layoutNames = { 'layouts/cmk75.json': 'CMK75 only', 'layouts/msi-b760m.json': 'MSI motherboard only', 'layouts/msi-cmk75.json': 'MSI motherboard + CMK75' };
let pendingOutput = '';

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
  byId('stop').disabled = state !== 'playing' && state !== 'starting';
  if (pendingOutput && state === 'playing') {
    notice(`Lighting active on ${pendingOutput}.`);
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
  if (layout.device === 'keyboard') return 'CMK75 only';
  const device = layout.device === 'msi' ? 'MSI motherboard' : 'Corsair Lighting Node Pro';
  return device + (layout.keyboard ? ' + CMK75' : ' only');
}

async function loadProject() {
  const response = await api('project');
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
  if (response.error) {
    setEffect(null);
    renderLibrary();
    notice(response.error);
    return;
  }
  const choices = [{ key: '', label: `Current profile · ${activeLayoutName(model.project.selectedLayout)}` }];
  for (const name of Object.keys(model.project.layouts)) {
    choices.push({ key: name, label: layoutNames[name] || name.split('/').at(-1).replace('.json', '') });
  }
  selectOptions(byId('layout-choice'), choices, '');
  byId('fps').value = model.project.fps;
  model.effects = await api('effects');
  notice();
  setEffect(model.effects.find(effect => effect.id === model.project.effect) || model.effects[0] || null);
}

function swatch(effect) {
  if (effect.screen) return 'screen';
  if (effect.audio) return 'audio';
  return ['rainbow', 'neon', 'side', 'solid'].find(word => effect.id.toLowerCase().includes(word)) || '';
}

function renderLibrary() {
  const term = byId('filter').value.trim().toLowerCase();
  const visible = model.effects.filter(effect => `${effect.title} ${effect.id}`.toLowerCase().includes(term));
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
  const panel = byId('parameters');
  panel.replaceChildren(...(effect?.controls || []).map(buildControl));
  renderLibrary();
  showPreviewMessage(effect?.error || (effect?.blocked ? 'This effect requires an unsupported SignalRGB feature.' : 'Render the effect to see its lighting preview.'));
  if (!disabled && !effect.screen && !effect.audio) renderPreview();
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
  } catch (error) {
    if (model.previewId === id) showPreviewMessage(error.message);
  }
}

async function save(play) {
  const value = draft();
  const selected = byId('layout-choice').selectedOptions[0];
  const output = value.layout ? selected.textContent : activeLayoutName(model.project.selectedLayout);
  await api('playback', value);
  model.project.effect = value.effect;
  model.project.parameters = { ...value.parameters };
  if (value.layout) {
    const active = await api('layout');
    model.project.selectedLayout = active.layout;
    byId('layout-choice').options[0].textContent = `Current profile · ${activeLayoutName(active.layout)}`;
    model.layout = null;
  }
  if (!play) {
    notice('Playback settings saved.');
    return;
  }
  notice(`Starting lighting for ${output}…`);
  try {
    const status = await api('start', {});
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
    return card;
  }));
  if (!devices.length) list.replaceChildren(node('p', 'empty', 'No supported USB lighting devices detected.'));
}

const editor = byId('layout-editor');
function sendLayout() {
  if (model.layout) editor.contentWindow?.postMessage({ type: 'signalrust-layout', layout: model.layout.layout }, location.origin);
}
async function loadLayout() {
  model.layout = await api('layout');
  if (!editor.hasAttribute('src')) editor.src = '/layout-editor';
  else sendLayout();
}
window.addEventListener('message', async (event) => {
  if (event.origin !== location.origin || event.source !== editor.contentWindow) return;
  if (event.data?.type === 'signalrust-layout-ready') sendLayout();
  if (event.data?.type === 'signalrust-save-layout' && model.layout) {
    let message;
    try {
      await api('layout', { file: model.layout.file, layout: event.data.layout });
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
    if (button.dataset.page === 'devices') scan().catch(error => notice(error.message));
    if (button.dataset.page === 'layout' && !model.layout) loadLayout().catch(error => notice(error.message));
  });
}

const run = (operation) => () => Promise.resolve().then(operation).catch(error => notice(error.message));
byId('filter').oninput = renderLibrary;
byId('reload').onclick = run(loadProject);
byId('preview').onclick = renderPreview;
byId('save').onclick = run(() => save(false));
byId('apply').onclick = run(() => save(true));
byId('stop').onclick = run(async () => { pendingOutput = ''; updateStatus(await api('stop', {})); });
byId('reload-layout').onclick = run(loadLayout);
byId('scan-devices').onclick = run(scan);
byId('profile').onchange = run(async () => { await api('profile', byId('profile').value); await loadProject(); });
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
    else if (previous?.message !== status.message && status.message && status.playback === 'stopped') notice(status.message);
  } catch {
    byId('connection').textContent = 'SignalRust is disconnected';
    document.querySelector('.connection-dot').classList.remove('live');
  }
}, 2500);
