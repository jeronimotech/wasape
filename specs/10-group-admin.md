# 10. Creating and managing groups

Group changes are iqs in the `w:g2` namespace.
- **Server-wide requests** (create, leave, join and invite info) go `to="g.us"`.
- **Requests about one group** go `to=<group jid>`.

All of them are `type="set"` unless noted. Read from the public WhatsApp Web bundle (`WASmaxGroups*RPC`, `WAWebGroupExitJob`, `WAWebGroupInviteJob`, `WAWebSendProfilePictureJob`, `WAWebMexFetchGroupInviteCodeJob`).

## Create

```
<iq type="set" xmlns="w:g2" to="g.us">
  <create subject="…" key="<random id>">
    <participant jid="…" [phone_number="…"]/>…
    [<description id="…"><body>text</body></description>]
    [<locked/>] [<announcement/>]
    [<ephemeral expiration="seconds"/>]
    [<membership_approval_mode><group_join state="on"/></membership_approval_mode>]
  </create>
</iq>
```

- `key` deduplicates retries of the same create.
- The reply holds `<group id=…>` with the same shape as a metadata query.
  - A participant that could not be added carries an `error` attribute: 403 means "privacy, invite only", 408 means "recently left", and 409 means "already in".
- Optional children `member_add_mode` take the text `admin_add` or `all_member_add`, and `member_link_mode` takes `admin_link` or `all_member_link`.

## Participants

| Action | Child |
|---|---|
| add | `<add><participant jid/>…</add>` |
| remove | `<remove><participant jid/>…</remove>` |
| promote to admin | `<promote><participant jid/>…</promote>` |
| demote | `<demote><participant jid/>…</demote>` |

- The reply echoes the child with one `<participant jid [error]>` per person.
- Add allows up to 1024 participants per request. The add errors are 403 (privacy: they can be sent an invite instead), 408, 409 and 421.

## Subject, description and settings

- **Subject:** `<subject>text</subject>`.
- **Description:** `<description id="<new id>" [prev="<current id>"]><body>text</body></description>`.
  - To clear it, send `<description id="…" prev="…" delete="true"/>`.
  - `prev` is the id the group metadata reports in `<description id>`.
- **Settings:** a set with one empty child each:

| Setting | On | Off |
|---|---|---|
| Only admins send | `announcement` | `not_announcement` |
| Only admins edit info | `locked` | `unlocked` |
| Disappearing messages | `<ephemeral expiration="N"/>` | `not_ephemeral` |

- **Join approval:** `<membership_approval_mode><group_join state="on"/>`. Use `state="off"` to turn it off.

## Join requests

- **List them:** a get with `<membership_approval_requests/>`. The reply has one `<membership_approval_request jid request_time [request_method]>` per request.
- **Answer them:**
  ```
  <membership_requests_action>
    <approve>|<reject><participant jid/>…</approve>|</reject>
  </membership_requests_action>
  ```

## Leave

`to="g.us"`: `<leave><group id="<group jid>"/>…</leave>`.

## Invite links

| Operation | Request | Reply |
|---|---|---|
| Reset the link (new code; the old link stops working) | to the group: `<invite/>` | `<invite code>` |
| Look up a code | get to `g.us`: `<invite code="…"/>` | `<group …>` with the group's metadata |
| Join with a code | set to `g.us`: `<invite code="…"/>` | `<group jid>`, or `<membership_approval_request>` when approval is on |

- The link is `https://chat.whatsapp.com/<code>`.
- **Reading the current code** without resetting it is no longer a `w:g2` query. WhatsApp Web uses a MEX (GraphQL) query:

```
<iq type="get" xmlns="w:mex" to="s.whatsapp.net">
  <query query_id="29247029834912157">{"variables":{"id":"<group jid>","query_context":"INVITE_CODE"}}</query>
</iq>
```

- The reply's `<result>` holds JSON with `data.xwa2_group_query_by_id.invite_code`.
- The `query_id` is a persisted-query id taken from the bundle in December 2026. It may change in later versions, so if it fails, reset the link instead.

## Picture

```
<iq type="set" xmlns="w:profile:picture" to="s.whatsapp.net" target="<group jid>">
  <picture type="image">JPEG bytes</picture>
</iq>
```

- The reply holds `<picture id>`.
- Sending the iq with no `<picture>` child removes the picture.
- WhatsApp Web sends a square JPEG of 640 × 640 pixels.

## Change notices

Every change, ours included, arrives at every device as:

```
<notification from=<group> type="w:gp2" participant=<author lid> participant_pn=<author pn> addressing_mode t>
  <action …/>
</notification>
```

The child is named for the change:
- `<subject subject s_o s_t/>`
- `<description id><body/></description>`
- `<announcement/>`, `<not_announcement/>`, and the other setting names
- `<ephemeral expiration/>`
- `<promote>`, `<demote>`, `<add>`, `<remove>` or `<leave>`, holding `<participant jid [phone_number]/>` children
- `<create key type="new"><group …/></create>`

## Verified live (2026-12-21)

All of these succeeded from a companion device:
- creating a group with one member;
- changing the subject and the description;
- `announcement`, and ephemeral at 86400 s;
- a picture (the reply was `<picture id>`);
- reading the invite code through MEX (`query_id` above);
- promoting the member.

Changes made on another phone (a new subject, and `not_announcement`) arrived as `w:gp2` notifications within seconds.
