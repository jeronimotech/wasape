// wasape panel. Everything from the API goes to the page as text, never HTML.
'use strict';

const ES = {
  keys: 'Llaves', numbers: 'Números', out: 'Salir', other: 'English',
  enterTitle: 'Entra a tu cuenta', enterText: 'Usa una llave de tu cuenta: empieza por wsp_.',
  key: 'Llave', remember: 'Recordar en este dispositivo', enter: 'Entrar',
  badKey: 'Esa llave no funciona. Revisa que esté completa.',
  noInvite: 'wasape está abierto solo por invitación. Si recibiste una, abre el enlace que te enviamos.',
  joinTitle: 'Abre tu cuenta', joinText: 'Tu invitación está lista. Solo faltan dos datos.',
  yourName: 'Tu nombre o el de tu empresa', email: 'Correo', emailHint: 'Para avisarte de tu cuenta',
  join: 'Abrir cuenta', savedTitle: 'Guarda tu llave',
  savedText: 'Con ella entras aquí y conectas tu sistema. No la podremos mostrar otra vez.',
  copy: 'Copiar', copied: 'Copiado', saved: 'Ya la guardé, entrar',
  planNumbers: (a, b) => `de ${b} números`, planMessages: (a, b) => `de ${b} mensajes este mes`,
  empty: 'Aquí van tus números de WhatsApp. Agrega el primero y vincúlalo en un minuto.',
  add: 'Agregar número', newTitle: 'Agregar número', nameLabel: 'Nombre',
  nameHint: 'Para reconocerlo tú, por ejemplo Ventas', back: 'Volver a los números', cancel: 'Cancelar',
  planFull: 'Tu plan no tiene espacio para otro número.',
  s: { connected: 'En línea', connecting: 'Conectando', starting: 'Conectando', reconnecting: 'Reconectando',
    qr_required: 'Falta vincularlo', code_required: 'Esperando que escribas el código', logged_out: 'Desvinculado desde el teléfono', stopped: 'Sin conectar' },
  welcome: 'Conecta tu primer número', languages: 'Idioma',
  tabs: { link: 'Vincular', try: 'Probar', hook: 'Avisos', api: 'Tu sistema', more: 'Ajustes' },
  st: { queued: 'En cola', sending: 'Enviando', sent: 'Enviado', failed: 'No se pudo enviar', canceled: 'Cancelado' },
  apiText: 'Así se envía un mensaje desde tu código. Cambia TU_LLAVE por una llave de tu cuenta.', yourKey: 'TU_LLAVE',
  copyId: 'Copiar identificador', makeKey: 'Crear una llave',
  callsTitle: 'Llamadas', callsText: 'wasape no contesta llamadas, pero puede rechazarlas por ti.',
  callsOn: 'Rechazar las llamadas entrantes', callsMsg: 'Mensaje para quien llama', callsHint: 'Opcional',
  linkTitle: 'Vincula tu WhatsApp', linkText: 'Es como abrir WhatsApp Web: tu teléfono sigue funcionando igual.',
  waitQr: 'Preparando el código',
  steps: ['Abre WhatsApp en el teléfono.', 'Entra a Dispositivos vinculados.', 'Toca Vincular un dispositivo y escanea este código.'],
  withPhone: 'Vincular con el número', withQr: 'Usar código QR',
  phoneLabel: 'Número de ese WhatsApp', getCode: 'Obtener código',
  codeText: 'Escribe este código en WhatsApp:', codeFor: (p) => `Para ${p}. Vence en tres minutos.`,
  codeSteps: ['WhatsApp te muestra una notificación: tócala y escribe el código.',
    'Si no la ves, abre WhatsApp y entra a Dispositivos vinculados.', 'Toca Vincular un dispositivo y luego Vincular con número de teléfono.'],
  risk: 'wasape no es de WhatsApp ni de Meta. WhatsApp puede bloquear números que usan servicios no oficiales: empieza con uno que puedas perder.',
  tryTitle: 'Envía un mensaje de prueba', to: 'Para', toHint: 'Con el indicativo del país, por ejemplo +57 300 123 4567',
  text: 'Mensaje', send: 'Enviar', sentQ: 'Mensaje en camino', hello: 'Hola desde wasape',
  hookTitle: 'Avisos a tu sistema', hookText: 'wasape llama a esta dirección cuando llega un mensaje o algo cambia.',
  url: 'Dirección (webhook)', save: 'Guardar', savedMsg: 'Guardado', remove: 'Quitar', removed: 'Quitado',
  secretText: 'Con este secreto compruebas que los avisos vienen de wasape:',
  idTitle: 'Para tu sistema', idText: 'El identificador de este número en la API:', docs: 'Ver la documentación',
  offTitle: 'Desvincular o eliminar', unlink: 'Desvincular WhatsApp', unlinkSure: 'Sí, desvincular', unlinked: 'Desvinculado',
  del: 'Eliminar número', delSure: 'Sí, eliminar número y sus datos', deleted: 'Número eliminado',
  offText: 'Al desvincular, wasape deja de recibir mensajes y puedes volver a vincular después. Al eliminar, se borran también los mensajes guardados.',
  keysText: 'Cada sistema puede tener su propia llave. Si una se filtra, revócala y las demás siguen funcionando.',
  neverUsed: 'Sin usar', used: (d) => `Usada el ${d}`, newKey: 'Crear llave', keyName: 'Nombre de la llave',
  keyHint: 'Por ejemplo, el sistema que la usará', revoke: 'Revocar', revokeSure: 'Sí, revocar', revoked: 'Llave revocada',
  current: 'La que usas ahora', net: 'No hay conexión con wasape. Revisa tu internet e inténtalo de nuevo.',
  operator: 'Esta es la llave del servidor: ves los números de todas las cuentas.',
};
const EN = {
  keys: 'Keys', numbers: 'Numbers', out: 'Sign out', other: 'Español',
  enterTitle: 'Sign in to your account', enterText: 'Use one of your account’s keys: it starts with wsp_.',
  key: 'Key', remember: 'Remember on this device', enter: 'Sign in',
  badKey: 'That key does not work. Check that it is complete.',
  noInvite: 'wasape is open by invitation only. If you got one, open the link we sent you.',
  joinTitle: 'Open your account', joinText: 'Your invitation is ready. Two details and you are in.',
  yourName: 'Your name or your company’s', email: 'Email', emailHint: 'So we can reach you about your account',
  join: 'Open account', savedTitle: 'Save your key',
  savedText: 'You sign in with it and connect your system with it. We cannot show it again.',
  copy: 'Copy', copied: 'Copied', saved: 'I saved it, sign in',
  planNumbers: (a, b) => `of ${b} numbers`, planMessages: (a, b) => `of ${b} messages this month`,
  empty: 'Your WhatsApp numbers go here. Add the first one and link it in a minute.',
  add: 'Add number', newTitle: 'Add number', nameLabel: 'Name',
  nameHint: 'So you can recognize it, for example Sales', back: 'Back to numbers', cancel: 'Cancel',
  planFull: 'Your plan has no room for another number.',
  s: { connected: 'Online', connecting: 'Connecting', starting: 'Connecting', reconnecting: 'Reconnecting',
    qr_required: 'Not linked yet', code_required: 'Waiting for you to type the code', logged_out: 'Unlinked from the phone', stopped: 'Not connected' },
  welcome: 'Connect your first number', languages: 'Language',
  tabs: { link: 'Link', try: 'Try it', hook: 'Notices', api: 'Your system', more: 'Settings' },
  st: { queued: 'Queued', sending: 'Sending', sent: 'Sent', failed: 'Could not be sent', canceled: 'Canceled' },
  apiText: 'This is how your code sends a message. Replace YOUR_KEY with one of your account’s keys.', yourKey: 'YOUR_KEY',
  copyId: 'Copy id', makeKey: 'Create a key',
  callsTitle: 'Calls', callsText: 'wasape does not answer calls, but it can reject them for you.',
  callsOn: 'Reject incoming calls', callsMsg: 'Message for the caller', callsHint: 'Optional',
  linkTitle: 'Link your WhatsApp', linkText: 'It is like opening WhatsApp Web: your phone keeps working as usual.',
  waitQr: 'Getting the code ready',
  steps: ['Open WhatsApp on the phone.', 'Go to Linked devices.', 'Tap Link a device and scan this code.'],
  withPhone: 'Link with the phone number', withQr: 'Use a QR code',
  phoneLabel: 'That WhatsApp’s number', getCode: 'Get code',
  codeText: 'Type this code in WhatsApp:', codeFor: (p) => `For ${p}. It expires in three minutes.`,
  codeSteps: ['WhatsApp shows you a notification: tap it and type the code.',
    'If you do not see it, open WhatsApp and go to Linked devices.', 'Tap Link a device, then Link with phone number.'],
  risk: 'wasape is not part of WhatsApp or Meta. WhatsApp may ban numbers that use unofficial services: start with one you can afford to lose.',
  tryTitle: 'Send a test message', to: 'To', toHint: 'With the country code, for example +57 300 123 4567',
  text: 'Message', send: 'Send', sentQ: 'Message on its way', hello: 'Hello from wasape',
  hookTitle: 'Notices to your system', hookText: 'wasape calls this address when a message arrives or something changes.',
  url: 'Address (webhook)', save: 'Save', savedMsg: 'Saved', remove: 'Remove', removed: 'Removed',
  secretText: 'Use this secret to check that notices come from wasape:',
  idTitle: 'For your system', idText: 'This number’s id in the API:', docs: 'Read the documentation',
  offTitle: 'Unlink or delete', unlink: 'Unlink WhatsApp', unlinkSure: 'Yes, unlink', unlinked: 'Unlinked',
  del: 'Delete number', delSure: 'Yes, delete the number and its data', deleted: 'Number deleted',
  offText: 'When you unlink, wasape stops receiving messages and you can link again later. When you delete, stored messages are erased too.',
  keysText: 'Each system can have its own key. If one leaks, revoke it and the rest keep working.',
  neverUsed: 'Never used', used: (d) => `Used on ${d}`, newKey: 'Create key', keyName: 'Key name',
  keyHint: 'For example, the system that will use it', revoke: 'Revoke', revokeSure: 'Yes, revoke', revoked: 'Key revoked',
  current: 'The one you are using', net: 'Cannot reach wasape. Check your internet and try again.',
  operator: 'This is the server’s key: you see the numbers of every account.',
};

let lang = localStorage.getItem('lang') || (navigator.language.startsWith('es') ? 'es' : 'en');
let T = lang === 'es' ? ES : EN;
let key = sessionStorage.getItem('key') || localStorage.getItem('key');
// Work of the page being shown; a new page cancels it.
let page = { alive: false };

const $ = (id) => document.getElementById(id);

/** An element: el('p', { class: 'x', onclick }, 'text', child…). */
function el(tag, props = {}, ...children) {
  const n = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (k.startsWith('on')) n.addEventListener(k.slice(2), v);
    else if (typeof v === 'boolean') n[k] = v;
    else if (v != null) n.setAttribute(k, v);
  }
  n.append(...children.flat().filter((c) => c != null && c !== false));
  return n;
}

function toast(text) {
  $('toast').textContent = text;
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => { $('toast').textContent = ''; }, 3200);
}

class ApiError extends Error {
  constructor(status, body) { super(body.detail || `HTTP ${status}`); this.status = status; this.type = body.type; }
}

async function request(method, path, body, raw) {
  let r;
  try {
    r = await fetch(path, {
      method, cache: 'no-store', credentials: 'omit',
      headers: { ...(key && { authorization: `Bearer ${key}` }), ...(body && { 'content-type': 'application/json' }) },
      body: body && JSON.stringify(body),
    });
  } catch { throw new Error(T.net); }
  if (!r.ok) throw new ApiError(r.status, await r.json().catch(() => ({})));
  if (raw) return r.blob();
  return r.status === 204 ? null : r.json();
}
const api = (method, path, body, raw) => request(method, `/v1${path}`, body, raw);

const copyButton = (value, label) => el('button', { type: 'button', onclick: async () => {
  try { await navigator.clipboard.writeText(value); toast(T.copied); } catch { /* the text can be selected */ }
} }, label ?? T.copy);

function copyBox(value) {
  return el('div', { class: 'secret' }, el('code', {}, value),
    copyButton(value));
}

function field(label, hint, input) {
  const id = `f${field.n = (field.n || 0) + 1}`;
  input.id = id;
  return el('div', {}, el('label', { for: id }, label, hint && el('small', {}, hint)), input);
}

/** A form that shows its own errors and cannot be sent twice at once. */
function form(submit, onsubmit, ...children) {
  const error = el('p', { class: 'error', role: 'alert' });
  const button = el('button', { class: 'main' }, submit);
  return el('form', { onsubmit: async (e) => {
    e.preventDefault();
    error.textContent = '';
    button.disabled = true;
    try { await onsubmit(e.target); } catch (err) { error.textContent = err.message; } finally { button.disabled = false; }
  } }, children, error, el('div', { class: 'row' }, button));
}

/** A button that asks again, in place, before doing something final. */
function sure(first, second, act) {
  const b = el('button', { type: 'button', class: 'danger', onclick: async () => {
    if (b.textContent === first) {
      b.textContent = second;
      setTimeout(() => { b.textContent = first; }, 6000);
      return;
    }
    b.disabled = true;
    try { await act(); } catch (e) { toast(e.message); } finally { b.disabled = false; }
  } }, first);
  return b;
}

const SVG = 'http://www.w3.org/2000/svg';
/** The wasape mark, with its layers drawn from the number's state. */
function seal(status) {
  const s = document.createElementNS(SVG, 'svg');
  const add = (tag, attrs) => {
    const n = document.createElementNS(SVG, tag);
    for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, v);
    s.append(n);
  };
  s.setAttribute('viewBox', '0 0 64 64');
  s.setAttribute('aria-hidden', 'true');
  add('rect', { x: 2, y: 2, width: 60, height: 60, rx: 18, class: 'bg' });
  add('rect', { x: 12, y: 12, width: 40, height: 40, rx: 12, class: 'ring' });
  add('rect', { x: 21, y: 21, width: 22, height: 22, rx: 7, class: 'ring' });
  add('circle', { cx: 32, cy: 32, r: 5, class: 'dot' });
  paint(s, status);
  return s;
}
function paint(s, status) {
  const c = ['seal'];
  if (status === 'connected') c.push('linked', 'online');
  if (status === 'reconnecting') c.push('linked');
  if (['connecting', 'starting', 'qr_required', 'code_required'].includes(status)) c.push('working');
  s.setAttribute('class', c.join(' '));
}
const phone = (state) => (state.jid ? `+${state.jid.split(/[:@]/)[0]}` : null);
const number = (n) => new Intl.NumberFormat(lang === 'es' ? 'es-CO' : 'en').format(n);

function show(...children) {
  $('main').replaceChildren(...children.flat().filter(Boolean));
}

/** The mark, large, opening up: the way in. */
function cover() {
  const s = document.createElementNS(SVG, 'svg');
  s.setAttribute('viewBox', '0 0 400 400');
  s.setAttribute('aria-hidden', 'true');
  for (const [i, r] of [[8, 96], [56, 78], [104, 58], [150, 36]]) {
    const n = document.createElementNS(SVG, 'rect');
    for (const [k, v] of Object.entries({ x: i, y: i, width: 400 - 2 * i, height: 400 - 2 * i, rx: r })) n.setAttribute(k, v);
    s.append(n);
  }
  const c = document.createElementNS(SVG, 'circle');
  for (const [k, v] of Object.entries({ cx: 200, cy: 200, r: 20 })) c.setAttribute(k, v);
  s.append(c);
  return el('div', { class: 'cover' }, brand(), s);
}
const brand = () => el('a', { class: 'brand', href: '#/' }, el('img', { src: '/panel/mark.svg', alt: '' }), 'wasape');
const language = () => el('button', { class: 'link', onclick: () => {
  lang = lang === 'es' ? 'en' : 'es';
  T = lang === 'es' ? ES : EN;
  localStorage.setItem('lang', lang);
  route();
} }, T.other);

function gate(...children) {
  document.body.className = 'enter';
  $('rail').hidden = true;
  show(cover(), el('div', { class: 'gate' }, children, el('div', { class: 'soft' }, language())));
}

function signOut() {
  key = null;
  sessionStorage.removeItem('key');
  localStorage.removeItem('key');
  location.hash = '#/';
  route();
}

// ---- before signing in ---------------------------------------------------

function enterPage() {
  const input = el('input', { type: 'password', autocomplete: 'current-password', required: true, spellcheck: 'false' });
  const keep = el('input', { type: 'checkbox' });
  gate(el('div', {}, el('h1', {}, T.enterTitle), el('p', { class: 'soft' }, T.enterText)),
    form(T.enter, async () => {
      key = input.value.trim();
      try { await api('GET', '/instances'); } catch (e) {
        key = null;
        throw e.status === 401 ? new Error(T.badKey) : e;
      }
      (keep.checked ? localStorage : sessionStorage).setItem('key', key);
      route();
    }, field(T.key, null, input), el('label', { class: 'check' }, keep, T.remember)),
    el('p', { class: 'soft' }, T.noInvite));
}

function joinPage(code) {
  const name = el('input', { autocomplete: 'organization', required: true, maxlength: 100 });
  const email = el('input', { type: 'email', autocomplete: 'email', required: true, maxlength: 100 });
  gate(el('div', {}, el('h1', {}, T.joinTitle), el('p', { class: 'soft' }, T.joinText)),
    form(T.join, async () => {
      const a = await request('POST', '/signup', { code, name: name.value, email: email.value });
      // The code is spent: keep it out of the address bar and history.
      history.replaceState(null, '', location.pathname);
      gate(el('div', {}, el('h1', {}, T.savedTitle), el('p', { class: 'soft' }, T.savedText)),
        copyBox(a.key),
        el('div', {}, el('button', { class: 'main', onclick: () => {
          key = a.key;
          sessionStorage.setItem('key', key);
          location.hash = '#/';
          route();
        } }, T.saved)));
    }, field(T.yourName, null, name), field(T.email, T.emailHint, email)));
}

// ---- the rail ------------------------------------------------------------

function gauge(used, max, label) {
  const p = el('progress', { max: Math.max(max, 1), value: Math.min(used, max), 'aria-hidden': 'true' });
  if (used >= max) p.className = 'full';
  return el('div', { class: 'gauge' }, el('div', {}, el('b', {}, number(used)), ` ${label}`), p);
}

let rail = { alive: false };

/** Draws the rail and keeps it current until the user signs out. */
async function openRail() {
  rail.alive = false;
  const me = { alive: true };
  rail = me;
  const list = el('ul', { class: 'numbers' });
  const plan = el('div', { class: 'foot' });
  const add = el('a', { class: 'add', href: '#/new' }, T.add);
  const links = el('nav', {});
  const box = el('div', {}, el('div', {}, brand()), list, add, plan);
  $('rail').replaceChildren(box);
  $('rail').hidden = false;
  me.mark = () => {
    for (const a of list.querySelectorAll('a')) {
      if (a.hash === location.hash) a.setAttribute('aria-current', 'page'); else a.removeAttribute('aria-current');
    }
  };
  me.load = async () => {
    // The operator's key has no account.
    const [{ data }, account] = await Promise.all([api('GET', '/instances'),
      api('GET', '/account').catch((e) => { if (e.status === 400) return null; throw e; })]);
    if (!me.alive) return null;
    list.replaceChildren(...data.map((i) => el('li', {}, el('a', { href: `#/n/${i.id}` }, seal(i.state.status),
      el('div', {}, el('b', {}, i.name), el('span', {}, T.s[i.state.status]))))));
    me.mark();
    add.hidden = account && account.usage.instances >= account.maxInstances;
    links.replaceChildren(...[account && el('a', { href: '#/keys' }, T.keys), language(),
      el('button', { class: 'link', onclick: signOut }, T.out)].filter(Boolean));
    plan.replaceChildren(...(account ? [
      gauge(account.usage.instances, account.maxInstances, T.planNumbers(0, number(account.maxInstances))),
      gauge(account.usage.messagesThisMonth, account.monthlyMessages, T.planMessages(0, number(account.monthlyMessages)))]
      : [el('p', {}, T.operator)]), links);
    me.data = data;
    me.account = account;
    return data;
  };
  await me.load();
  (async () => {
    while (me.alive) {
      await sleep(5000);
      if (me.alive && !document.hidden) await me.load().catch((e) => { if (e.status === 401) signOut(); });
    }
  })();
}

// ---- pages ---------------------------------------------------------------

const back = () => el('a', { class: 'back', href: '#/' }, T.back);
const sheet = (...children) => show(el('div', { class: 'page' }, children));

function homePage() {
  // Wide screens show the numbers and one of them; go to the first.
  if (rail.data.length) {
    if (matchMedia('(min-width: 860px)').matches) location.replace(`#/n/${rail.data[0].id}`);
    return;
  }
  sheet(el('div', { class: 'empty' }, seal('stopped'), el('h1', {}, T.welcome), el('p', { class: 'soft' }, T.empty),
    el('button', { class: 'main', onclick: () => { location.hash = '#/new'; } }, T.add)));
}

function newPage() {
  const name = el('input', { required: true, maxlength: 100 });
  sheet(back(), el('h1', {}, T.newTitle), el('div', { class: 'panel' },
    form(T.add, async () => {
      const i = await api('POST', '/instances', { name: name.value });
      await rail.load();
      location.hash = `#/n/${i.id}`;
    }, field(T.nameLabel, T.nameHint, name))));
  name.focus();
}

/** Linking a phone, by QR code or with its number. */
function linkView(base, first) {
  // On a phone, the WhatsApp to link is usually on that same phone, where a
  // QR code on the screen cannot be scanned.
  let byPhone = first.status === 'code_required' || matchMedia('(pointer: coarse)').matches;
  let last = first.status;
  let shown = null;
  const heart = el('div');
  const how = el('ol');
  const swap = el('button', { type: 'button', class: 'link', onclick: async () => {
    byPhone = !byPhone;
    shown = null;
    // A code in use holds the connection: let it go first.
    if (last === 'code_required') await api('POST', `${base}/stop`).catch(() => {});
    last = 'stopped';
    draw({ status: last });
    if (!byPhone) start();
  } });
  const start = () => api('POST', `${base}/connect`).catch((e) => toast(e.message));
  const tel = el('input', { type: 'tel', required: true, autocomplete: 'tel' });
  const ask = form(T.getCode, () => api('POST', `${base}/link-code`, { phone: tel.value }), field(T.phoneLabel, T.toHint, tel));

  async function draw(state) {
    last = state.status;
    if (last === 'code_required') byPhone = true;
    const typing = last === 'code_required';
    const want = byPhone ? (typing ? state.code : 'ask') : (state.qr ?? 'wait');
    swap.textContent = byPhone ? T.withQr : T.withPhone;
    if (want === shown) return;
    if (!byPhone && state.qr) {
      const blob = await api('GET', `${base}/qr?format=svg`, null, true).catch(() => null);
      if (!blob || byPhone) return;
      const src = URL.createObjectURL(blob);
      heart.className = 'heart qr';
      heart.replaceChildren(el('img', { src, alt: 'QR', onload: () => URL.revokeObjectURL(src) }));
    } else if (!byPhone) {
      heart.className = 'heart qr';
      heart.replaceChildren(T.waitQr);
    } else if (typing) {
      const tiles = [...state.code].map((c) => el('span', { 'aria-hidden': 'true' }, c));
      tiles.splice(4, 0, el('i'));
      heart.className = 'heart code';
      heart.replaceChildren(el('p', {}, T.codeText), el('div', { class: 'tiles', role: 'img', 'aria-label': [...state.code].join(' ') }, tiles),
        copyButton(state.code), el('p', { class: 'soft' }, T.codeFor(`+${state.phone}`)));
    } else {
      heart.className = 'heart ask';
      heart.replaceChildren(ask);
    }
    how.replaceChildren(...(byPhone ? T.codeSteps : T.steps).map((s) => el('li', {}, s)));
    shown = want;
  }
  if (!byPhone && ['stopped', 'logged_out'].includes(last)) start();
  draw(first);
  return {
    draw,
    node: el('div', { class: 'linking' },
      el('div', { class: 'envelope' }, el('div', {}, el('div', {}, heart))),
      el('div', { class: 'how' }, el('h2', {}, T.linkTitle), el('p', { class: 'soft' }, T.linkText), how, el('div', {}, swap),
        el('p', { class: 'risk' }, T.risk))),
  };
}

/** A test message, as the conversation it is. */
function tryView(base) {
  const to = el('input', { class: 'to', type: 'tel', required: true, autocomplete: 'off' });
  const text = el('textarea', { rows: 1, required: true, 'aria-label': T.text });
  text.value = T.hello;
  const talk = el('div', { class: 'talk', 'aria-live': 'polite' });
  const send = form(T.send, async () => {
    const m = await api('POST', `${base}/messages`, { type: 'text', to: to.value, text: text.value });
    const state = el('small', {}, T.st.queued);
    const bubble = el('div', { class: 'bubble' }, text.value, state);
    talk.append(bubble);
    text.value = '';
    for (let n = 0; n < 60 && talk.isConnected; n++) {
      await sleep(1000);
      const now = await api('GET', `${base}/messages/${m.id}`).catch(() => null);
      if (!now) continue;
      state.textContent = T.st[now.status] ?? now.status;
      if (now.status === 'failed') bubble.classList.add('bad');
      if (['sent', 'failed', 'canceled'].includes(now.status)) return;
    }
  }, field(T.to, T.toHint, to), talk);
  const row = send.querySelector('.row');
  row.className = 'write';
  row.prepend(text);
  // Following the message must not hold the next one back.
  const button = row.querySelector('button');
  new MutationObserver(() => { if (text.value === '') button.disabled = false; }).observe(button, { attributes: true });
  text.addEventListener('input', () => { button.disabled = false; });
  return el('div', { class: 'panel' }, el('h2', {}, T.tryTitle), el('div', { class: 'chat' }, send));
}

function hookView(base, i) {
  const url = el('input', { type: 'url', required: true, placeholder: 'https://', value: i.webhook?.url ?? '' });
  const secret = el('div', { class: 'panel' });
  const remove = el('button', { type: 'button', hidden: !i.webhook, onclick: async () => {
    try {
      await api('DELETE', `${base}/webhook`);
      i.webhook = null;
      url.value = '';
      secret.replaceChildren();
      remove.hidden = true;
      toast(T.removed);
    } catch (e) { toast(e.message); }
  } }, T.remove);
  const save = form(T.save, async () => {
    // Events chosen through the API stay as they were.
    i.webhook = await api('PUT', `${base}/webhook`, { url: url.value, ...(i.webhook?.events && { events: i.webhook.events }) });
    secret.replaceChildren(el('p', {}, T.secretText), copyBox(i.webhook.secret));
    remove.hidden = false;
    toast(T.savedMsg);
  }, field(T.url, null, url));
  save.querySelector('.row').append(remove);
  return el('div', { class: 'panel' }, el('h2', {}, T.hookTitle), el('p', { class: 'soft' }, T.hookText), save, secret);
}

function apiView(i) {
  const curl = `curl ${location.origin}/v1/instances/${i.id}/messages \\\n`
    + `  -H "Authorization: Bearer ${T.yourKey}" \\\n  -H "Content-Type: application/json" \\\n`
    + `  -d '{"type": "text", "to": "+57 300 123 4567", "text": "${T.hello}"}'`;
  return el('div', { class: 'panel' }, el('h2', {}, T.idTitle), el('p', { class: 'soft' }, T.apiText),
    el('div', { class: 'secret' }, el('code', {}, curl), el('div', { class: 'row' }, copyButton(curl), copyButton(i.id, T.copyId),
      rail.account && el('a', { href: '#/keys' }, T.makeKey),
      el('a', { href: 'https://github.com/jeronimotech/wasape/blob/main/docs/api.md', rel: 'noopener', target: '_blank' }, T.docs))));
}

function moreView(base, state) {
  const on = el('input', { type: 'checkbox' });
  const text = el('textarea', { rows: 2, maxlength: 1000 });
  const message = field(T.callsMsg, T.callsHint, text);
  const calls = form(T.save, async () => {
    await api('PUT', `${base}/call-settings`, { autoReject: on.checked, message: text.value.trim() || null });
    toast(T.savedMsg);
  }, el('label', { class: 'check' }, on, T.callsOn), message);
  message.hidden = true;
  on.addEventListener('change', () => { message.hidden = !on.checked; });
  api('GET', `${base}/call-settings`).then((c) => {
    on.checked = c.autoReject;
    text.value = c.message ?? '';
    message.hidden = !on.checked;
  }).catch(() => {});
  const linked = ['connected', 'reconnecting'].includes(state.status);
  return el('div', { class: 'panel' }, el('h2', {}, T.callsTitle), el('p', { class: 'soft' }, T.callsText), calls, el('hr'),
    el('h2', {}, T.offTitle), el('p', { class: 'soft' }, T.offText),
    el('div', { class: 'row' },
      linked && sure(T.unlink, T.unlinkSure, async () => { await api('POST', `${base}/logout`); toast(T.unlinked); }),
      sure(T.del, T.delSure, async () => {
        await api('DELETE', base);
        toast(T.deleted);
        await rail.load();
        location.hash = '#/';
      })));
}

async function numberPage(me, id) {
  const base = `/instances/${id}`;
  const i = await api('GET', base);
  if (!me.alive) return;
  let state = i.state;
  let tab = null;
  let link = null;
  const mark = seal(state.status);
  const line = el('p', { role: 'status' });
  const tabs = el('div', { class: 'tabs', role: 'tablist' });
  const body = el('div', { role: 'tabpanel' });
  sheet(back(), el('div', { class: 'who' }, mark, el('div', {}, el('h1', {}, i.name), line)), tabs, body);

  const linked = () => ['connected', 'reconnecting'].includes(state.status);
  const open = (name) => {
    tab = name;
    link = name === 'link' ? linkView(base, state) : null;
    body.replaceChildren(link ? link.node
      : { try: () => tryView(base), hook: () => hookView(base, i), api: () => apiView(i), more: () => moreView(base, state) }[name]());
    const names = [linked() ? 'try' : 'link', 'hook', 'api', 'more'];
    tabs.replaceChildren(...names.map((n) => el('button', { type: 'button', role: 'tab', 'aria-selected': String(n === tab),
      onclick: () => { open(n); tabs.querySelector('[aria-selected=true]').focus(); } }, T.tabs[n])));
  };
  open(linked() ? 'try' : 'link');

  while (me.alive) {
    const was = linked();
    paint(mark, state.status);
    const says = [phone(state), T.s[state.status]].filter(Boolean).join(', ');
    if (line.textContent !== says) line.textContent = says;
    if (link) await link.draw(state);
    await sleep(linked() ? 4000 : 1500);
    if (!me.alive) return;
    state = await api('GET', `${base}/status`);
    if (!me.alive) return;
    if (was !== linked()) {
      // Linked or unlinked just now: show what comes next.
      rail.load().catch(() => {});
      open(linked() ? 'try' : 'link');
    }
  }
}

async function keysPage(me) {
  const list = el('ul', { class: 'keys' });
  const fresh = el('div', { class: 'panel' });
  const load = async () => {
    const { data } = await api('GET', '/account/keys');
    if (!me.alive) return;
    const day = (t) => new Date(t * 1000).toLocaleDateString(lang === 'es' ? 'es-CO' : 'en');
    list.replaceChildren(...data.map((k) => el('li', {},
      el('div', {}, el('b', {}, k.name), ' ', el('code', {}, `${k.prefix}…`),
        el('div', { class: 'soft' }, k.lastUsedAt ? T.used(day(k.lastUsedAt)) : T.neverUsed)),
      key.startsWith(k.prefix) ? el('span', { class: 'soft' }, T.current)
        : sure(T.revoke, T.revokeSure, async () => { await api('DELETE', `/account/keys/${k.id}`); toast(T.revoked); await load(); }))));
  };
  const name = el('input', { required: true, maxlength: 100 });
  sheet(back(), el('div', { class: 'panel' }, el('h1', {}, T.keys), el('p', { class: 'soft' }, T.keysText)), list, fresh,
    el('div', { class: 'panel' }, form(T.newKey, async () => {
      const k = await api('POST', '/account/keys', { name: name.value });
      fresh.replaceChildren(el('h2', {}, T.savedTitle), el('p', { class: 'soft' }, T.savedText), copyBox(k.key));
      name.value = '';
      await load();
    }, field(T.keyName, T.keyHint, name))));
  await load();
}

// ---- routing -------------------------------------------------------------

const sleep = (ms) => new Promise((r) => { setTimeout(r, ms); });
let railFor = null;

async function route() {
  page.alive = false;
  const me = { alive: true };
  page = me;
  document.documentElement.lang = lang;
  const hash = location.hash.slice(1);
  const join = hash.match(/^join=([\w-]+)$/);
  if (join || !key) {
    rail.alive = false;
    railFor = null;
    if (join) { key = null; joinPage(join[1]); } else enterPage();
    return;
  }
  // Pages survive a lost connection; any other error ends them.
  for (;;) {
    try {
      if (railFor !== key + lang) { await openRail(); railFor = key + lang; }
      if (!me.alive) return;
      document.body.className = 'app';
      const home = !hash || hash === '/';
      document.body.dataset.view = home && rail.data.length ? 'list' : 'page';
      rail.mark();
      const id = hash.match(/^\/n\/([\w-]+)$/);
      if (id) await numberPage(me, id[1]);
      else if (hash === '/new') newPage();
      else if (hash === '/keys' && rail.account) await keysPage(me);
      else homePage();
      return;
    } catch (e) {
      if (!me.alive) return;
      if (e.status === 401) return signOut();
      if (e.status === 404 && hash !== '/') { location.hash = '#/'; return; }
      if (e instanceof ApiError) { document.body.className = 'app'; sheet(el('p', { class: 'error', role: 'alert' }, e.message)); return; }
      toast(e.message);
      await sleep(4000);
      if (!me.alive) return;
    }
  }
}

addEventListener('hashchange', () => { route(); $('main').focus({ preventScroll: true }); scrollTo(0, 0); });
route();
