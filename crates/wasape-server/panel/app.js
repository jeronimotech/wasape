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
  tabs: { link: 'Vincular', try: 'Probar', claude: 'Claude Code', hook: 'Avisos', api: 'Tu sistema', more: 'Ajustes' },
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
  dvLink: '¿Usas Claude Code? Abre una cuenta gratis para manejarlo desde WhatsApp', dvTitle: 'Claude Code en tu WhatsApp, gratis',
  dvText: 'El plan Dev incluye un número, un computador, tres proyectos y 1.500 mensajes al mes. Solo sirve para hablar con tu agente.',
  dvPrivate: 'Si vinculas tu propio número, no miramos ni guardamos tus otros chats.', dvSend: 'Enviarme el enlace', dvEmail: 'Te enviamos un enlace para entrar. Sirve también si perdiste tu llave.',
  dvSent: 'Revisa tu correo', dvSentText: (e) => `Si todo está bien, en un minuto te llega un enlace a ${e}. Mira también en spam.`,
  dvFull: 'Ya no hay cupos', dvFullText: 'Quedaste en la lista de espera: te escribimos cuando se abra uno. Mientras tanto puedes correr wasape en tu computador, gratis y sin límites.', dvSelf: 'Cómo correrlo',
  dvOpen: 'Abrir mi cuenta', dvOpenText: 'Vas a recibir tu llave. Si ya tenías una, dejará de servir.', dvPlan: 'Plan Dev, gratis: un número para hablar con tu agente. Se desconecta si pasas un mes sin usarlo.',
  dvStats: (d) => `Plan Dev: ${d.accounts} de ${d.seats} cupos, ${d.connected} números en línea, ${d.agentsToday} agentes hoy, ${d.waiting} en espera.`, agForget: 'Quitar', agForgetSure: 'Sí, quitar', agForgotten: 'Proyecto quitado',
  agTitle: 'Claude Code por WhatsApp', agText: 'Escríbele a Claude Code desde tu teléfono. Cada proyecto tiene su propio grupo, y solo obedece a los teléfonos que autorices.',
  agNone: 'Todavía no hay computadores conectados.', agGuide: 'Cómo conectarlo', agObeys: (p) => `Obedece a ${p}`, agPerm: 'puede aprobar permisos', agNoPerm: 'los permisos se aprueban en el computador',
  agOpen: 'abierto', agShut: 'cerrado', agExposed: 'en pausa: hay alguien más en el grupo', agCut: 'Desconectar', agCutSure: 'Sí, desconectar', agCutDone: 'Computador desconectado',
  agOthers: 'Escribirles a otras personas', agOthersNo: 'No, solo a mí', agOthersFrom: (n) => `Sí, desde ${n}`, agOthersHint: 'Claude redacta y tú apruebas cada mensaje con 👍 en el grupo. Hasta 20 al día. Quien lo recibe ve el número que elijas.', agOthersDev: 'Con un plan de pago, Claude también puede escribirles a tus contactos cuando lo apruebes.',
  coTitle: 'Conectar un computador', coCheck: 'Comprueba que este código sea el mismo que ves en tu terminal. Si tú no lo pediste, cierra esta página.', coName: (n) => `Computador: ${n}`,
  coNumber: 'Número de WhatsApp que usará Claude', coPhone: 'Tu teléfono', coPhoneHint: 'El único que Claude va a obedecer, con el indicativo del país',
  coPerm: 'Puedo aprobar permisos desde WhatsApp', coPermText: 'Sin esto, Claude te escribe por WhatsApp, pero los permisos solo se aprueban en el computador.',
  coRisk: 'Quien pueda usar ese WhatsApp podrá darle órdenes a Claude en tu computador. Activa la verificación en dos pasos de WhatsApp.',
  coYes: 'Conectar', coDone: 'Computador conectado', coDoneText: 'Vuelve a tu terminal: Claude ya puede escribirte. Puedes desconectarlo cuando quieras en la pestaña Claude Code de este número.',
  coNeed: 'Primero conecta un número de WhatsApp para Claude. Lo mejor es que no sea el tuyo, para que el teléfono te avise cuando te escriba.',
  plan: 'Plan', planTitle: 'Tu plan', month: 'al mes', has: (n, m) => `${n === 1 ? '1 número' : `${number(n)} números`} y ${number(m)} mensajes al mes`,
  until: (d) => `Pagado hasta el ${d}.`, trial: (d) => `De prueba hasta el ${d}.`, forever: 'Tu cuenta no tiene fecha de vencimiento.',
  dueSoon: (d) => `Tu plan vence el ${d}. Paga para que tus números sigan en línea.`,
  late: (d) => `Tu plan ya venció. Tus números se desconectan el ${d}.`,
  stopped: (d) => `Tu plan venció y tus números están desconectados. Al pagar vuelven solos. Si no pagas antes del ${d}, se borran con sus mensajes.`,
  terms: 'Acepto los ', termsLink: 'términos del servicio y el tratamiento de datos',
  pay: 'Pagar un mes', paySame: 'Pagar otro mes', payChange: 'Cambiar a este plan', yours: 'Tu plan actual',
  payHow: 'Pagas en la página de Bold, mes a mes. No hay cobros automáticos: te avisamos antes de que venza. Los precios son en dólares y Bold cobra en pesos con la TRM del día. No llevan IVA: es un servicio de computación en la nube, excluido por el artículo 476, numeral 21, del Estatuto Tributario.',
  payKeep: 'Si pagas antes de tiempo o cambias de plan, los días que te quedan se suman.',
  bigger: '¿Necesitas más números?', talk: 'Escríbenos',
  waiting: 'Estamos confirmando tu pago con Bold. Puede tardar un par de minutos.', paid: 'Pago recibido. Gracias.',
  history: 'Pagos', voided: 'Anulado', leads: 'Solicitudes', noLeads: 'Todavía nadie ha escrito desde la página.',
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
  tabs: { link: 'Link', try: 'Try it', claude: 'Claude Code', hook: 'Notices', api: 'Your system', more: 'Settings' },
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
  dvLink: 'Do you use Claude Code? Open a free account to control it from WhatsApp', dvTitle: 'Claude Code on your WhatsApp, free',
  dvText: 'The Dev plan includes one number, one computer, three projects and 1,500 messages a month. It is only for talking with your agent.',
  dvPrivate: 'If you link your own number, we do not look at or keep your other chats.', dvSend: 'Send me the link', dvEmail: 'We send you a link to sign in. It also works if you lost your key.',
  dvSent: 'Check your email', dvSentText: (e) => `If all is well, a link will reach ${e} in a minute. Look in spam too.`,
  dvFull: 'There are no seats left', dvFullText: 'You are on the waiting list: we will write to you when one opens. Meanwhile you can run wasape on your computer, free and without limits.', dvSelf: 'How to run it',
  dvOpen: 'Open my account', dvOpenText: 'You will get your key. If you already had one, it will stop working.', dvPlan: 'Dev plan, free: one number to talk with your agent. It disconnects if you go a month without using it.',
  dvStats: (d) => `Dev plan: ${d.accounts} of ${d.seats} seats, ${d.connected} numbers online, ${d.agentsToday} agents today, ${d.waiting} waiting.`, agForget: 'Remove', agForgetSure: 'Yes, remove', agForgotten: 'Project removed',
  agTitle: 'Claude Code on WhatsApp', agText: 'Write to Claude Code from your phone. Each project has a group of its own, and it only obeys the phones you authorize.',
  agNone: 'No computers are connected yet.', agGuide: 'How to connect one', agObeys: (p) => `Obeys ${p}`, agPerm: 'can approve permissions', agNoPerm: 'permissions are approved on the computer',
  agOpen: 'open', agShut: 'closed', agExposed: 'paused: someone else is in the group', agCut: 'Disconnect', agCutSure: 'Yes, disconnect', agCutDone: 'Computer disconnected',
  agOthers: 'Write to other people', agOthersNo: 'No, only to me', agOthersFrom: (n) => `Yes, from ${n}`, agOthersHint: 'Claude writes, and you approve each message with 👍 in the group. Up to 20 a day. Whoever gets it sees the number you choose.', agOthersDev: 'With a paid plan, Claude can also write to your contacts when you approve it.',
  coTitle: 'Connect a computer', coCheck: 'Check that this code is the one you see in your terminal. If you did not ask for it, close this page.', coName: (n) => `Computer: ${n}`,
  coNumber: 'WhatsApp number that Claude will use', coPhone: 'Your phone', coPhoneHint: 'The only one Claude will obey, with the country code',
  coPerm: 'I can approve permissions from WhatsApp', coPermText: 'Without this, Claude writes to you on WhatsApp, but permissions are only approved on the computer.',
  coRisk: 'Whoever can use that WhatsApp will be able to give Claude orders on your computer. Turn on two-step verification in WhatsApp.',
  coYes: 'Connect', coDone: 'Computer connected', coDoneText: 'Go back to your terminal: Claude can write to you now. You can disconnect it whenever you want in this number’s Claude Code tab.',
  coNeed: 'First connect a WhatsApp number for Claude. It is best if it is not yours, so that your phone notifies you when it writes.',
  plan: 'Plan', planTitle: 'Your plan', month: 'a month', has: (n, m) => `${n === 1 ? '1 number' : `${number(n)} numbers`} and ${number(m)} messages a month`,
  until: (d) => `Paid until ${d}.`, trial: (d) => `On trial until ${d}.`, forever: 'Your account has no end date.',
  dueSoon: (d) => `Your plan ends on ${d}. Pay to keep your numbers online.`,
  late: (d) => `Your plan has ended. Your numbers disconnect on ${d}.`,
  stopped: (d) => `Your plan ended and your numbers are disconnected. They come back when you pay. If you do not pay before ${d}, they are deleted with their messages.`,
  terms: 'I accept the ', termsLink: 'terms of service and how my data is used',
  pay: 'Pay for a month', paySame: 'Pay for another month', payChange: 'Switch to this plan', yours: 'Your current plan',
  payHow: 'You pay on Bold’s page, month by month. Nothing is charged automatically: we tell you before it ends. Prices are in US dollars; Bold charges in Colombian pesos at the day’s official rate.',
  payKeep: 'If you pay early or change plans, the days you have left are added.',
  bigger: 'Need more numbers?', talk: 'Write to us',
  waiting: 'We are confirming your payment with Bold. It can take a couple of minutes.', paid: 'Payment received. Thank you.',
  history: 'Payments', voided: 'Voided', leads: 'Requests', noLeads: 'Nobody has written from the website yet.',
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
  const free = el('p');
  const input = el('input', { type: 'password', autocomplete: 'current-password', required: true, spellcheck: 'false' });
  const keep = el('input', { type: 'checkbox' });
  gate(el('div', {}, el('h1', {}, T.enterTitle), el('p', { class: 'soft' }, T.enterText)),
    form(T.enter, async () => {
      key = input.value.trim();
      const typed = key;
      try { await api('GET', '/instances'); } catch (e) {
        key = e.status === 402 ? typed : null;
        if (e.status === 401) throw new Error(T.badKey);
        // It can still come in and pay.
        if (e.status !== 402) throw e;
      }
      (keep.checked ? localStorage : sessionStorage).setItem('key', key);
      route();
    }, field(T.key, null, input), el('label', { class: 'check' }, keep, T.remember)),
    el('p', { class: 'soft' }, T.noInvite), free);
  request('GET', '/dev').then((d) => { if (d.open) free.append(el('a', { href: '#dev' }, T.dvLink)); }).catch(() => {});
}

/** The key of a new account: shown now and never again. */
function savedPage(fresh) {
  gate(el('div', {}, el('h1', {}, T.savedTitle), el('p', { class: 'soft' }, T.savedText)), copyBox(fresh),
    el('div', {}, el('button', { class: 'main', onclick: () => {
      key = fresh;
      sessionStorage.setItem('key', key);
      location.hash = '#/';
      route();
    } }, T.saved)));
}

const termsBox = (agree, url) => el('label', { class: 'check' }, agree, el('span', {}, T.terms, el('a', { href: url, target: '_blank', rel: 'noopener' }, T.termsLink)));

/** The free plan for agents: asking for it, and the link that opens it. */
async function devPage() {
  const plan = await request('GET', '/dev').catch(() => ({}));
  if (!plan.open) { location.hash = '#/'; return; }
  const email = el('input', { type: 'email', autocomplete: 'email', required: true, maxlength: 100 });
  const agree = el('input', { type: 'checkbox', required: true });
  gate(el('div', {}, el('h1', {}, T.dvTitle), el('p', { class: 'soft' }, T.dvText)), el('p', { class: 'soft' }, T.dvPrivate),
    form(T.dvSend, async () => {
      const { status } = await request('POST', '/dev', { email: email.value, acceptTerms: true, lang });
      if (status === 'full') {
        gate(el('div', {}, el('h1', {}, T.dvFull), el('p', {}, T.dvFullText)),
          el('div', {}, el('a', { class: 'button', href: `https://wasape.com/${lang === 'es' ? 'es/guias' : 'guides'}/docker/` }, T.dvSelf)));
      } else gate(el('div', {}, el('h1', {}, T.dvSent), el('p', {}, T.dvSentText(email.value))));
    }, field(T.email, T.dvEmail, email), plan.termsUrl && termsBox(agree, plan.termsUrl)));
}
function devOpenPage(token) {
  gate(el('div', {}, el('h1', {}, T.dvTitle), el('p', { class: 'soft' }, T.dvOpenText)), form(T.dvOpen, async () => {
    const a = await request('POST', '/dev/confirm', { token });
    history.replaceState(null, '', location.pathname);
    savedPage(a.key);
  }));
}

function joinPage(code) {
  const name = el('input', { autocomplete: 'organization', required: true, maxlength: 100 });
  const email = el('input', { type: 'email', autocomplete: 'email', required: true, maxlength: 100 });
  const agree = el('input', { type: 'checkbox', required: true });
  const terms = el('label', { class: 'check', hidden: true });
  agree.disabled = true;
  request('GET', '/signup').then(({ termsUrl }) => {
    if (!termsUrl) return;
    agree.disabled = false;
    terms.replaceWith(termsBox(agree, termsUrl));
  }).catch((e) => toast(e.message));
  gate(el('div', {}, el('h1', {}, T.joinTitle), el('p', { class: 'soft' }, T.joinText)),
    form(T.join, async () => {
      const a = await request('POST', '/signup', { code, name: name.value, email: email.value, acceptTerms: agree.checked, lang });
      // The code is spent: keep it out of the address bar and history.
      history.replaceState(null, '', location.pathname);
      savedPage(a.key);
    }, field(T.yourName, null, name), field(T.email, T.emailHint, email), terms));
}

// ---- the rail ------------------------------------------------------------

function gauge(used, max, label) {
  const p = el('progress', { max: Math.max(max, 1), value: Math.min(used, max), 'aria-hidden': 'true' });
  if (used >= max) p.className = 'full';
  return el('div', { class: 'gauge' }, el('div', {}, el('b', {}, number(used)), ` ${label}`), p);
}

const day = (t) => new Date(t * 1000).toLocaleDateString(lang === 'es' ? 'es-CO' : 'en', { day: 'numeric', month: 'long', year: 'numeric' });
/** What to say about a plan that is ending, if anything. */
function dueText(a) {
  if (!a?.paidUntil) return null;
  const now = Date.now() / 1000;
  if (a.status === 'unpaid') return T.stopped(day(a.erasedAt));
  if (a.paidUntil < now) return T.late(day(a.stopsAt));
  return a.paidUntil < now + 5 * 86400 ? T.dueSoon(day(a.paidUntil)) : null;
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
  const due = el('div', { class: 'due' });
  const box = el('div', {}, el('div', {}, brand()), due, list, add, plan);
  $('rail').replaceChildren(box);
  $('rail').hidden = false;
  me.mark = () => {
    for (const a of list.querySelectorAll('a')) {
      if (a.hash === location.hash) a.setAttribute('aria-current', 'page'); else a.removeAttribute('aria-current');
    }
  };
  me.load = async () => {
    // The operator's key has no account.
    const [{ data }, account] = await Promise.all([
      api('GET', '/instances').catch((e) => { if (e.status === 402) return { data: [] }; throw e; }),
      api('GET', '/account').catch((e) => { if (e.status === 400) return null; throw e; })]);
    if (!me.alive) return null;
    me.plans ??= account ? (await api('GET', '/account/plans')).data : [];
    const alarm = dueText(account);
    due.replaceChildren(...(alarm ? [el('a', { href: '#/plan' }, alarm)] : []));
    list.replaceChildren(...data.map((i) => el('li', {}, el('a', { href: `#/n/${i.id}` }, seal(i.state.status),
      el('div', {}, el('b', {}, i.name), el('span', {}, T.s[i.state.status]))))));
    me.mark();
    add.hidden = account && (account.status === 'unpaid' || account.usage.instances >= account.maxInstances);
    links.replaceChildren(...[me.plans?.length > 0 && el('a', { href: '#/plan' }, T.plan),
      account ? el('a', { href: '#/keys' }, T.keys) : el('a', { href: '#/leads' }, T.leads), language(),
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
  if (rail.account?.status === 'unpaid') { location.replace('#/plan'); return; }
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
      el('a', { href: 'https://wasape.com/docs/api/', rel: 'noopener', target: '_blank' }, T.docs))));
}

const guide = () => `https://wasape.com/${lang === 'es' ? 'es/guias' : 'guides'}/claude-code/`;

/** From which number an agent may write to other people, if any. */
const othersSelect = (from) => el('select', {}, el('option', { value: '' }, T.agOthersNo),
  rail.data.map((i) => el('option', { value: i.id, selected: i.id === from }, T.agOthersFrom([i.name, phone(i.state)].filter(Boolean).join(', ')))));

/** Computers whose Claude Code uses this number. */
function claudeView(base) {
  const list = el('ul', { class: 'keys' });
  const load = async () => {
    const { data } = await api('GET', `${base}/agents`);
    const others = (a) => {
      const from = othersSelect(a.contactsFrom);
      from.addEventListener('change', async () => {
        try { await api('PATCH', `${base}/agents/${a.id}`, { contactsFrom: from.value || null }); toast(T.savedMsg); } catch (e) { toast(e.message); await load(); }
      });
      return field(T.agOthers, T.agOthersHint, from);
    };
    const talk = (a) => (s) => el('li', { class: s.exposed ? 'bad' : s.open ? 'on' : null }, `${s.name}, ${s.exposed ? T.agExposed : s.open ? T.agOpen : T.agShut} `,
      !s.open && el('span', { class: 'forget' }, sure(T.agForget, T.agForgetSure, async () => { await api('DELETE', `${base}/agents/${a.id}/sessions/${s.id}`); toast(T.agForgotten); await load(); })));
    list.replaceChildren(...data.map((a) => el('li', {},
      el('div', {}, el('b', {}, a.name), el('div', { class: 'soft' }, `${T.agObeys(a.owners.join(', '))}; ${a.permissions ? T.agPerm : T.agNoPerm}`),
        a.sessions.length > 0 && el('ul', { class: 'talks' }, a.sessions.map(talk(a))),
        !isDev() && others(a)),
      sure(T.agCut, T.agCutSure, async () => { await api('DELETE', `${base}/agents/${a.id}`); toast(T.agCutDone); await load(); }))));
    if (!data.length) list.replaceChildren(el('li', { class: 'soft' }, T.agNone));
  };
  load().catch((e) => toast(e.message));
  return el('div', { class: 'panel' }, el('h2', {}, T.agTitle), el('p', { class: 'soft' }, T.agText), list, isDev() && el('p', { class: 'soft' }, T.agOthersDev),
    el('div', {}, el('a', { href: guide(), rel: 'noopener', target: '_blank' }, T.agGuide)));
}

/** Approving a computer that shows `code`. */
async function connectPage(me, code) {
  const ask = await api('GET', `/connect/${code}`);
  if (!me.alive) return;
  const ready = rail.data.filter((i) => i.state.status === 'connected');
  const head = [el('h1', {}, T.coTitle), el('p', { class: 'code' }, code), el('p', {}, T.coName(ask.name)), el('p', { class: 'soft' }, T.coCheck)];
  if (!ready.length) {
    const next = rail.data.length ? [`#/n/${rail.data[0].id}`, T.tabs.link] : ['#/new', T.add];
    sheet(back(), el('div', { class: 'panel' }, head, el('p', { class: 'error' }, T.coNeed), el('div', {}, el('a', { class: 'button', href: next[0] }, next[1]))));
    return;
  }
  const which = el('select', {}, ready.map((i) => el('option', { value: i.id }, [i.name, phone(i.state)].filter(Boolean).join(', '))));
  const tel = el('input', { type: 'tel', required: true, autocomplete: 'tel' });
  const perm = el('input', { type: 'checkbox' });
  const from = othersSelect();
  sheet(back(), el('div', { class: 'panel' }, head, form(T.coYes, async () => {
    await api('POST', `/instances/${which.value}/agents`, { code, owners: [tel.value], permissions: perm.checked, lang, ...(from.value && { contactsFrom: from.value }) });
    sheet(back(), el('div', { class: 'panel' }, el('h1', {}, T.coDone), el('p', {}, T.coDoneText)));
  }, field(T.coNumber, null, which), field(T.coPhone, T.coPhoneHint, tel),
  el('div', {}, el('label', { class: 'check' }, perm, T.coPerm), el('p', { class: 'soft' }, T.coPermText)), !isDev() && field(T.agOthers, T.agOthersHint, from), el('p', { class: 'risk' }, T.coRisk))));
}

const isDev = () => rail.account?.plan === 'dev';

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
  if (!isDev()) api('GET', `${base}/call-settings`).then((c) => {
    on.checked = c.autoReject;
    text.value = c.message ?? '';
    message.hidden = !on.checked;
  }).catch(() => {});
  const linked = ['connected', 'reconnecting'].includes(state.status);
  return el('div', { class: 'panel' }, !isDev() && [el('h2', {}, T.callsTitle), el('p', { class: 'soft' }, T.callsText), calls, el('hr')],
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
      : { try: () => tryView(base), claude: () => claudeView(base), hook: () => hookView(base, i), api: () => apiView(i), more: () => moreView(base, state) }[name]());
    const names = isDev() ? [...(linked() ? [] : ['link']), 'claude', 'more'] : [linked() ? 'try' : 'link', 'claude', 'hook', 'api', 'more'];
    tabs.replaceChildren(...names.map((n) => el('button', { type: 'button', role: 'tab', 'aria-selected': String(n === tab),
      onclick: () => { open(n); tabs.querySelector('[aria-selected=true]').focus(); } }, T.tabs[n])));
  };
  const start = () => (linked() ? (isDev() ? 'claude' : 'try') : 'link');
  open(start());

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
      open(start());
    }
  }
}

async function keysPage(me) {
  const list = el('ul', { class: 'keys' });
  const fresh = el('div', { class: 'panel' });
  const load = async () => {
    const { data } = await api('GET', '/account/keys');
    if (!me.alive) return;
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

async function planPage(me) {
  const money = (n, c) => new Intl.NumberFormat(lang === 'es' ? 'es-CO' : 'en', { style: 'currency', currency: c, currencyDisplay: 'code', maximumFractionDigits: 0 }).format(n);
  const status = el('p', { role: 'status' });
  const plans = el('ul', { class: 'plans' });
  const past = el('div', { class: 'panel' });
  const draw = async () => {
    const { data } = await api('GET', '/account/payments');
    const a = rail.account;
    if (!me.alive) return data;
    status.textContent = isDev() ? T.dvPlan : dueText(a) ?? (a.paidUntil ? (a.plan ? T.until : T.trial)(day(a.paidUntil)) : T.forever);
    status.className = dueText(a) ? 'error' : 'soft';
    plans.replaceChildren(...rail.plans.map((p) => {
      const mine = p.id === a.plan;
      const error = el('p', { class: 'error', role: 'alert' });
      const b = el('button', { class: a.plan && !isDev() && !mine ? null : 'main', onclick: async () => {
        b.disabled = true;
        error.textContent = '';
        try { location.assign((await api('POST', '/account/checkout', { plan: p.id })).url); } catch (e) { error.textContent = e.message; b.disabled = false; }
      } }, mine ? T.paySame : a.plan && !isDev() ? T.payChange : T.pay);
      return el('li', { class: mine ? 'mine' : null }, el('div', {}, el('h2', {}, p.name), mine && el('span', { class: 'soft' }, T.yours)),
        el('p', { class: 'price' }, el('b', {}, money(p.price, p.currency)), ` ${T.month}`),
        el('p', { class: 'soft' }, T.has(p.maxInstances, p.monthlyMessages)), error, el('div', {}, b));
    }));
    past.replaceChildren(...(data.length ? [el('h2', {}, T.history), el('ul', { class: 'keys' }, data.map((p) => el('li', {},
      el('div', {}, el('b', {}, rail.plans.find((x) => x.id === p.plan)?.name ?? p.plan), ' ', el('span', { class: 'soft' }, day(p.paidAt ?? p.createdAt))),
      el('span', {}, money(p.amount, p.currency), p.status === 'voided' && ` (${T.voided})`))))] : []));
    return data;
  };
  const wait = el('p', { class: 'wait', role: 'status', hidden: true });
  sheet(back(), el('div', { class: 'panel' }, el('h1', {}, T.planTitle), status, wait), plans,
    el('div', { class: 'panel' }, el('p', { class: 'soft' }, T.payHow), el('p', { class: 'soft' }, T.payKeep),
      el('p', { class: 'soft' }, T.bigger, ' ', el('a', { href: `https://wasape.com/${lang === "es" ? "es/precios" : "pricing"}/#enterprise` }, T.talk))), past);
  const known = (await draw()).length;
  // Back from Bold: its address says nothing we can trust, so ask our own server.
  if (!new URLSearchParams(location.search).has('paid')) return;
  history.replaceState(null, '', location.pathname + location.hash);
  const recent = (list) => list.some((p) => p.status === 'approved' && p.paidAt > Date.now() / 1000 - 120);
  wait.textContent = T.waiting;
  wait.hidden = false;
  for (let n = 0; n < 60 && me.alive; n++) {
    const list = await api('GET', '/account/payments').then((r) => r.data);
    if (list.length > known || recent(list)) {
      await rail.load();
      await draw();
      wait.textContent = T.paid;
      return;
    }
    await sleep(5000);
  }
}

async function leadsPage(me) {
  const { data } = await api('GET', '/admin/leads');
  if (!me.alive) return;
  const dev = await api('GET', '/admin/dev');
  if (!me.alive) return;
  sheet(back(), el('h1', {}, T.leads), dev.seats > 0 && el('p', { class: 'soft' }, T.dvStats(dev)), data.length ? el('ul', { class: 'keys leads' }, data.map((l) => el('li', {},
    el('div', {}, el('b', {}, l.name), l.company && `, ${l.company}`, ' ', el('span', { class: 'soft' }, day(l.createdAt)),
      el('div', {}, el('a', { href: `mailto:${encodeURIComponent(l.email).replace('%40', '@')}` }, l.email), l.numbers && `, ${l.numbers}`),
      l.message && el('p', { class: 'said' }, l.message)))))
    : el('p', { class: 'soft' }, T.noLeads));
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
  const dev = hash.match(/^dev(?:=([\w-]+))?$/);
  if (join || dev || !key) {
    rail.alive = false;
    railFor = null;
    if (join) { key = null; joinPage(join[1]); } else if (dev) { key = null; if (dev[1]) devOpenPage(dev[1]); else await devPage(); } else enterPage();
    return;
  }
  // Pages survive a lost connection; any other error ends them.
  for (;;) {
    try {
      if (railFor !== key + lang) { await openRail(); railFor = key + lang; }
      if (!me.alive) return;
      document.body.className = 'app';
      // Bold sends people back here without the part after #.
      if (!hash && location.search.includes('paid=') && rail.plans.length) { location.replace('#/plan'); return; }
      const home = !hash || hash === '/';
      document.body.dataset.view = home && rail.data.length ? 'list' : 'page';
      rail.mark();
      const id = hash.match(/^\/n\/([\w-]+)$/);
      const connect = hash.match(/^\/connect\/([A-Za-z]{4}-?[A-Za-z]{4})$/);
      if (id) await numberPage(me, id[1]);
      else if (connect) await connectPage(me, connect[1].toUpperCase());
      else if (hash === '/new') newPage();
      else if (hash === '/keys' && rail.account && rail.account.status !== 'unpaid') await keysPage(me);
      else if (hash === '/plan' && rail.plans.length) await planPage(me);
      else if (hash === '/leads' && !rail.account) await leadsPage(me);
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
