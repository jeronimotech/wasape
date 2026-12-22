# 14. Channels

WhatsApp Web calls them newsletters; ids end in `@newsletter`. Read from the public bundle (`WAWebMex*NewsletterJob`, `WASmaxMessagePublishNewsletterRPC`, `WASmaxNewslettersGetNewsletterMessagesRPC`) and checked live on 2026-12-21.

**Posts are not encrypted.** They are public, and travel to the server as plain `Message` protos. Our engine refuses to use this path for any other kind of chat.

## Managing: MEX queries

`<iq type="get" xmlns="w:mex" to="s.whatsapp.net"><query query_id>{"variables":{…}}</query></iq>`. The reply is `<result>` with JSON: `data`, or `errors[]` with `extensions.error_code`.

| Operation | `query_id` | Variables | Result field |
|---|---|---|---|
| Create | 25149874324715067 | `input{name, description, picture}` | `xwa2_newsletter_create` |
| Update | 24250201037901610 | `newsletter_id, updates{name, description, picture}` | `xwa2_newsletter_update` |
| Delete | 30062808666639665 | `newsletter_id` | `xwa2_newsletter_delete_v2` |
| Follow | 24404358912487870 | `newsletter_id` | `xwa2_newsletter_join_v2` |
| Unfollow | 9767147403369991 | `newsletter_id` | `xwa2_newsletter_leave_v2` |
| Get | 27456920720571478 | `input{key, type: JID or INVITE, view_role}, fetch_*` | `xwa2_newsletter` |
| List | 25399611239711790 | `fetch_wamo_sub, fetch_status_metadata` | `xwa2_newsletter_subscribed` |

- `picture` is a base64 JPEG.
- The ids are persisted queries from December 2026 and may change.
- The link is `https://whatsapp.com/channel/<invite>`.

## Publishing

```
<message to=<channel> id type="text|media" [edit] [media_id]>
  <plaintext [mediatype]>Message proto</plaintext>
</message>
```

- The server's `<ack>` carries `server_id`, the post's number in the channel (the first was 100). `error` on the ack means refused.
- **Edit:** `edit="3"`, under the original post's id. The plaintext is the whole new post. Wrapping it in a `MESSAGE_EDIT` protocol message is accepted by the server, but the iPhone then hides the post.
- **Delete:** `edit="8"`, under the original id, with an empty `<plaintext/>`.
- **React:** `<message to id server_id type="reaction"><reaction code="🔥"/></message>`. To remove it, `edit="7"` and an empty `<reaction/>`.
- **Files:** POST the raw file to `https://<host>/newsletter/newsletter-<type>/<token>?auth&token`, where the token is the URL-safe base64 of its SHA-256. The reply's `handle` goes in `media_id`. The proto has `directPath` and `fileSha256`, but no media key.

## Reading

- **Past posts:** `<iq type="get" xmlns="newsletter" to="s.whatsapp.net"><messages type="jid" jid count [before=<server_id>]/></iq>`. The reply has `<messages><message server_id id type t [is_sender] [edit]>`, with `<plaintext>`, `<reactions>` and view counts.
- **New posts:** `<message from=<channel> server_id …>` with `<plaintext>`. Answer with a plain `<ack class="message">`, not a receipt.
- Edits and deletes arrive the same way, with `edit` and the original id.

## Checked live

- **Worked:** create, update (description and picture), list, get by link, delete; publish text and a photo, edit, react, delete a post; read and download; receive a post published from the owner's phone.
- **Not checked:** following and unfollowing, posts from channels we only follow, video, removing a reaction, and view counts.
