---
path: guides/claude-code
title: Control Claude Code from WhatsApp
short: Claude Code on WhatsApp
description: Talk to Claude Code from your phone with an open-source plugin: a WhatsApp group for each project, permissions approved with a thumbs up, photos and files. Set up in ten minutes.
checked: We used it with a real number and Claude Code 2.1.355 on macOS: messages, a permission approved from the phone, and a photo. We have not tried it on Windows or Linux. Messages to other people pass our automatic tests, but we have not used them with real numbers yet.
---
Claude Code works on your computer, and you talk to it from WhatsApp: ask for something, answer its questions, approve what it wants to run, and get the result on your phone.

- **A group for each project.** Open Claude Code in three folders and you have three groups, each with its own agent. They do not get mixed up.
- **Permissions with a thumb.** When Claude needs permission, it asks in the group. You react with 👍 or 👎.
- **Photos and files**, both ways.
- **It obeys only you.** The server checks who writes, by their WhatsApp identity. What others write never reaches your computer.

The plugin is [open source](https://github.com/jeronimotech/wasape-claude). Neither it nor wasape is affiliated with Anthropic, WhatsApp or Meta.

## What you need

- [Claude Code](https://code.claude.com/docs/en/quickstart) 2.1.234 or newer, and [Node](https://nodejs.org) 20 or newer.
- **A wasape account.** The [Dev plan is free](https://app.wasape.com/panel#dev) and needs no invitation. You can also use [another plan](/pricing/) or [your own wasape](/guides/).
- **A WhatsApp number for Claude**, connected to it. It is best if it is not yours: that way your phone notifies you when Claude writes. WhatsApp can ban numbers that use unofficial clients, so use one you can afford to lose.
- On a Team or Enterprise plan, an administrator has to [enable channels](https://code.claude.com/docs/en/channels#enterprise-controls) first.

## 1. Install the plugin

In Claude Code:

```
/plugin marketplace add jeronimotech/wasape-claude
/plugin install wasape@wasape
```

Close Claude Code and open it again.

## 2. Connect your computer

```
/wasape:login
```

With your own server, add its address: `/wasape:login https://wasape.example.com`.

A page of wasape opens. Sign in, **check that the code is the one in your terminal**, and choose the number Claude will use and your own phone. Decide there whether you want to approve permissions from WhatsApp.

## 3. Start Claude Code with WhatsApp

In the folder of your project:

```sh
claude --dangerously-load-development-channels plugin:wasape@wasape
```

> **Claude Code will warn you, and with reason.** Channels are in preview, and only those on Anthropic's list start without a warning. The warning says not to use this option with channels downloaded from the internet, and this is one. Before you accept, look at [the code](https://github.com/jeronimotech/wasape-claude) and at [what protects you and what does not](https://github.com/jeronimotech/wasape-claude/blob/main/SECURITY.md).

A group called **Claude · your-folder** appears on your phone. Write there.

To type less, add this to your `~/.zshrc` or `~/.bashrc`, and start with `claudew`:

```sh
alias claudew='claude --dangerously-load-development-channels plugin:wasape@wasape'
```

## So that it does not ask before each answer

Sending you a message is also using a tool. Allow it once in `~/.claude/settings.json`:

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

The last one is for writing to other people. Allowing it here sends nothing: each message waits for your 👍 on WhatsApp.

## Have Claude write to other people

Ask it: "tell Ana the meeting moved to 4". Claude writes the message, and the draft reaches you in the group with the recipient and the exact text. With 👍 it goes out as it is; with 👎 it is discarded. To change something, say so and you get another one.

It is off at first, and not part of the Dev plan. Turn it on in the panel, in the number's **Claude Code** tab, and choose which number the messages go out from. That is the number people will see: if they should come from you, connect your own WhatsApp to wasape and choose it there.

- **Nothing goes out without you.** The server only takes your reaction to the draft, or a quote of it that says "yes", within an hour.
- **One person at a time**, and up to 20 messages a day from each number. It is not for campaigns.
- **By phone or by name.** The name has to be saved in the contacts of the number that sends. If several are alike, Claude sees those names and the last four digits, to ask you which one.
- **Text only, and one way.** Claude does not see what they answer: replies reach that number's WhatsApp.

## Several projects at once

Open a terminal in each folder and start Claude Code in all of them. Each one has its own group, and always the same one: when you come back tomorrow, the conversation is still there. If you open the same folder twice, the second gets another group.

If you write to a project that is not open, wasape answers that nobody is listening. That message is not saved for later, so that Claude does not act on old orders.

## How it protects you

- **Only your phone.** Even if someone else gets into the group, they are not heard. And while they are there, nothing goes in or out.
- **A key that opens only this.** Your computer cannot see the number's other chats. Only if you let it write to other people can it look up a contact by name. If you lose it, disconnect it in the panel, in the number's **Claude Code** tab.
- **Each permission counts once**, for one request, for an hour.

**What it does not cover:** whoever has your unlocked WhatsApp can give Claude orders. Turn on two-step verification in WhatsApp, and if you work with something delicate, connect without permissions from the phone. The wasape server also reads these conversations to deliver them: if you would rather trust nobody, [run it yourself](/guides/).

## What the free plan includes

One number, one computer, one phone, three projects and 1,500 messages a month. It is only for talking with your agent: it cannot write to anyone else or use the API. If the number you link is your own, wasape does not look at or keep your other chats. There are 100 seats, and numbers that go a month without use are disconnected.

## If something does not work

- **The group does not appear:** type `/wasape:status`. If WhatsApp did not let us add you, it gives you a link to join.
- **"the Dev plan is for 3 projects":** remove one in the panel, in the number's Claude Code tab.
- **"blocked by org policy":** an administrator has to enable channels.
- **"someone else is in the WhatsApp group":** remove that person from the number's own phone.
- **It says nobody is listening:** Claude Code is not open in that folder, or was started without the option in step 3.
