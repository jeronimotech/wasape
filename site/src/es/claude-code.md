---
path: es/guias/claude-code
title: Maneja Claude Code desde WhatsApp
short: Claude Code por WhatsApp
description: Habla con Claude Code desde tu teléfono con un plugin de código abierto: un grupo de WhatsApp por proyecto, permisos con un pulgar arriba, fotos y archivos. Listo en diez minutos.
checked: Lo usamos con un número real y Claude Code 2.1.355 en macOS: mensajes, un permiso aprobado desde el teléfono y una foto. No lo hemos probado en Windows ni en Linux. Los mensajes a otras personas pasan nuestras pruebas automáticas, pero aún no los hemos usado con números reales.
---
Claude Code trabaja en tu computador y tú le hablas por WhatsApp: le pides algo, respondes sus preguntas, apruebas lo que quiere ejecutar y recibes el resultado en el teléfono.

- **Un grupo por proyecto.** Abre Claude Code en tres carpetas y tienes tres grupos, cada uno con su agente. No se mezclan.
- **Permisos con un pulgar.** Cuando Claude necesita permiso, pregunta en el grupo. Reaccionas con 👍 o 👎.
- **Fotos y archivos**, en los dos sentidos.
- **Solo te obedece a ti.** El servidor comprueba quién escribe, por su identidad de WhatsApp. Lo que escriban otros nunca llega a tu computador.

El plugin es de [código abierto](https://github.com/jeronimotech/wasape-claude). Ni él ni wasape tienen relación con Anthropic, WhatsApp o Meta.

## Qué necesitas

- [Claude Code](https://code.claude.com/docs/en/quickstart) 2.1.234 o más nuevo, y [Node](https://nodejs.org) 20 o más nuevo.
- **Una cuenta de wasape.** El [plan Dev es gratis](https://app.wasape.com/panel#dev) y no necesita invitación. También sirve [otro plan](/es/precios/) o [tu propio wasape](/es/guias/).
- **Un número de WhatsApp para Claude**, conectado a ella. Mejor si no es el tuyo: así el teléfono te avisa cuando Claude escribe. WhatsApp puede bloquear números que usan clientes no oficiales, así que usa uno que puedas perder.
- En un plan Team o Enterprise, un administrador tiene que [activar los canales](https://code.claude.com/docs/en/channels#enterprise-controls) primero.

## 1. Instala el plugin

En Claude Code:

```
/plugin marketplace add jeronimotech/wasape-claude
/plugin install wasape@wasape
```

Cierra Claude Code y ábrelo de nuevo.

## 2. Conecta tu computador

```
/wasape:login
```

Con tu propio servidor, agrega su dirección: `/wasape:login https://wasape.example.com`.

Se abre una página de wasape. Entra, **comprueba que el código sea el de tu terminal** y elige el número que usará Claude y tu teléfono. Ahí decides si quieres aprobar permisos desde WhatsApp.

## 3. Abre Claude Code con WhatsApp

En la carpeta de tu proyecto:

```sh
claude --dangerously-load-development-channels plugin:wasape@wasape
```

> **Claude Code te va a advertir, y con razón.** Los canales están en vista previa y solo los de la lista de Anthropic abren sin aviso. La advertencia dice que no uses esta opción con canales descargados de internet, y este es uno. Antes de aceptar, mira [el código](https://github.com/jeronimotech/wasape-claude) y [qué te protege y qué no](https://github.com/jeronimotech/wasape-claude/blob/main/SECURITY.md) (en inglés).

En tu teléfono aparece un grupo llamado **Claude · tu-carpeta**. Escribe ahí.

Para escribir menos, agrega esto a tu `~/.zshrc` o `~/.bashrc` y ábrelo con `claudew`:

```sh
alias claudew='claude --dangerously-load-development-channels plugin:wasape@wasape'
```

## Para que no pregunte antes de cada respuesta

Mandarte un mensaje también es usar una herramienta. Permítelo una sola vez en `~/.claude/settings.json`:

```json
{
  "permissions": {
    "allow": [
      "mcp__plugin_wasape_whatsapp__reply",
      "mcp__plugin_wasape_whatsapp__react",
      "mcp__plugin_wasape_whatsapp__edit_message",
      "mcp__plugin_wasape_whatsapp__message_contact"
    ]
  }
}
```

La última es para escribirles a otras personas. Permitirla aquí no envía nada: cada mensaje espera tu 👍 en WhatsApp.

## Que Claude les escriba a otras personas

Pídele «escríbele a Ana que la reunión pasó a las 4». Claude redacta, y en el grupo te llega el borrador con el destinatario y el texto exacto. Con 👍 sale tal cual; con 👎 se descarta. Si quieres cambiar algo, díselo y te manda otro.

Viene apagado y no está en el plan Dev. Actívalo en el panel, en la pestaña **Claude Code** del número, y elige desde qué número saldrán. Quien reciba el mensaje verá ese número: si quieres que lo reciba de ti, conecta tu propio WhatsApp a wasape y elígelo ahí.

- **Nada sale sin ti.** El servidor solo acepta tu reacción al borrador, o que lo cites y respondas «sí», durante una hora.
- **De a una persona**, y hasta 20 mensajes al día por número. No sirve para campañas.
- **Por teléfono o por nombre.** El nombre tiene que estar guardado en los contactos del número que envía. Si hay varios parecidos, Claude ve esos nombres y los últimos cuatro dígitos para preguntarte cuál es.
- **Solo texto, y solo de ida.** Claude no ve lo que te respondan: la respuesta llega al WhatsApp de ese número.

## Varios proyectos al tiempo

Abre una terminal en cada carpeta y arranca Claude Code en todas. Cada una tiene su grupo, y siempre el mismo: si vuelves mañana, la conversación sigue ahí. Si abres dos veces la misma carpeta, la segunda recibe otro grupo.

Si le escribes a un proyecto que no está abierto, wasape te responde que nadie está escuchando. Ese mensaje no se guarda para después, para que Claude no actúe sobre órdenes viejas.

## Cómo te protege

- **Solo tu teléfono.** Aunque alguien más entre al grupo, no se le hace caso. Y mientras esté ahí, nada entra ni sale.
- **Una llave que solo abre esto.** Tu computador no puede ver los demás chats del número. Solo si le permites escribir a otras personas, puede buscar un contacto por su nombre. Si lo pierdes, desconéctalo en el panel, en la pestaña **Claude Code** del número.
- **Cada permiso vale una vez**, para una petición, durante una hora.

**Lo que no cubre:** quien tenga tu WhatsApp desbloqueado puede darle órdenes a Claude. Activa la verificación en dos pasos de WhatsApp y, si trabajas con algo delicado, conéctate sin permisos desde el teléfono. El servidor de wasape también lee estas conversaciones para entregarlas: si prefieres no confiar en nadie, [córrelo tú](/es/guias/).

## Qué incluye el plan gratis

Un número, un computador, un teléfono, tres proyectos y 1.500 mensajes al mes. Solo sirve para hablar con tu agente: no puede escribirle a nadie más ni usar la API. Si el número que vinculas es el tuyo, wasape no mira ni guarda tus otros chats. Hay 100 cupos, y los números que pasan un mes sin usarse se desconectan.

## Si algo no funciona

- **No aparece el grupo:** escribe `/wasape:status`. Si WhatsApp no nos dejó agregarte, te da un enlace para entrar.
- **«the Dev plan is for 3 projects»:** quita uno en el panel, en la pestaña Claude Code del número.
- **«blocked by org policy»:** un administrador tiene que activar los canales.
- **«hay alguien más en el grupo de WhatsApp»:** saca a esa persona desde el teléfono del número de Claude.
- **Dice que nadie está escuchando:** Claude Code no está abierto en esa carpeta, o lo abriste sin la opción del paso 3.
