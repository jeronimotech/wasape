# 06 — Groups

Facts verified against the live server on 2026-12-21, from our own traffic. WhatsApp Web
loads its group RPC builders lazily (`WASmaxGroups…RPC`), so the query shapes below come
from what the server accepted and answered, not from the bundle.

## Metadata
- **Groups we belong to:**
  `<iq type="get" xmlns="w:g2" to="g.us"><participating><participants/><description/></participating></iq>`.
  - The result is `<groups>` with one `<group>` per group, or `<groups/>` when there are none.
- **One group:** `<iq type="get" xmlns="w:g2" to=<group>@g.us><query request="interactive"/></iq>`.
  - The result is one `<group>`.
- **The `<group>` element** carries `id`, `subject`, `creation`, `creator` and `addressing_mode` (`lid` for a group created on 2026-12-21).
  - Its `<participant jid [type="admin"|"superadmin"] [phone_number]>` children list LIDs.
  - `phone_number` appears for some participants only. In our test it appeared for our own account, not for the other member.

## Receiving
- A group message arrives as `<message from=<group> participant=<sender device> notify …>`. Its children are:
  - a `pkmsg` or `msg` carrying a `SenderKeyDistributionMessage` (on first contact);
  - an `skmsg` with the content.
- The sender key is stored under (group, participant). The `skmsg` in the same stanza decrypts with it (see 05-signal).

## Sending (verified live: delivered to both member devices, read receipt from the member)
1. Fetch the group (`query`) for its participants and `addressing_mode`.
   - Our address in the group is our LID (in `lid` mode) or our phone-number JID (in `pn` mode).
2. usync the devices of every participant user (`context="message"`), our own included. Skip our own device.
3. Create our sender key for the group on first use. Its distribution message is taken *before* encrypting, so it covers this message.
4. Every device that does not have our key yet gets a `Message{senderKeyDistributionMessage{groupId, axolotlSenderKeyDistributionMessage}}`, 1:1 encrypted, in `<participants>`.
   - We remember which devices got the key. Devices that already have it get nothing per-device.
5. Send one stanza:
   `<message id to=<group> type="text" addressing_mode="lid"><participants><to jid><enc v="2" type="pkmsg|msg"/></to>…</participants><enc v="2" type="skmsg"/>[<device-identity>]</message>`.
   - The `skmsg` carries the padded content, with `messageContextInfo.messageSecret`.
   - We attach no device-list metadata in groups (WhatsApp Web's `populateICDCMeta` runs on the 1:1 path).
6. **Receipts** come `from=<group> participant=<device>`:
   - `delivery` and `read` from members;
   - `sender` from our own primary.

## Sender key rotation
- Before each group send we compare the group's current devices with the devices that have our key.
- If any device holding our key is gone (a member left, or a device was unlinked):
  - we drop our sender key for the group and create a new one;
  - we distribute the new key to every current device.
- A removed device therefore cannot read anything sent after it left.
- This relies only on the member list at send time, not on group notifications.
- Tested with unit tests. Not exercised live yet: that needs someone to leave a group.

## Not done yet
- Answering retry receipts for group messages: we resend 1:1 only.
- Admin actions: create, add or remove participants, change subject, invite links.
