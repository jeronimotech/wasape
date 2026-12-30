# Profile pictures and locations

Status: read from the public WhatsApp Web bundle (`WASmaxProfilePictureGetRPC`, `WAWebGetProfilePicJob`, `WAWebContactProfilePicThumbBridge`, `WAWebProfilePicThumbCollection`, `WAWebGenerateLocationMessageProto`, `WAWebParseLocationMessageProto`, `WAWebBackendJobsCommon`, `WAWebE2EProtoUtils`; client revision 1061063115).

## Asking for a picture

```
<iq type="get" xmlns="w:profile:picture" to="s.whatsapp.net" target=<jid>>
  <picture type="image"|"preview" query="url" [id] [common_gid=<group>]>[<tctoken>bytes</tctoken>]</picture>
</iq>
```

- `target` is the person's LID when it is known; WhatsApp Web looks it up first for phone numbers. It can also be a group.
- `tctoken` is the trust token the person gave us (see [12](12-presence.md)). Without one, WhatsApp Web names a group in common in `common_gid`.
- `id` is the picture we already have.

The reply holds `<picture id type url direct_path [hash]/>`, or nothing. Errors: 400, 401 (`not-authorized`), 404 (`item-not-found`), 429 (`rate-overlimit`), 500, 501, 503. WhatsApp Web takes 401 and 404 as "no picture", and keeps the old one on 423 and 429.

## Locations

- A place is `locationMessage` with `degreesLatitude`, `degreesLongitude`, and optionally `name`, `address`, `url` and `jpegThumbnail`.
- The stanza's `type` is `media`, and the `<enc>` has `mediatype="location"` (`livelocation` if `isLive`). There is no file to upload.
- On receipt, WhatsApp Web refuses latitudes beyond ±90 and longitudes beyond ±180, and cuts names at 256 characters and addresses at 1024.
- `liveLocationMessage` starts a location shared live.

## Verified live (2026-12-29)

- Pictures of a person by phone number and by LID, full and preview, and of a group member naming the group: `<picture id type url …/>`, and the address downloads a JPEG without any key.
- Accounts and groups without a picture, and a number without WhatsApp: no picture.
- Locations with and without a name, to a person and to a group: accepted by the server, no retry receipts, and shown on the map by the phone. An integrator also reported one with a name and an address shown correctly by WhatsApp Desktop.
- **Not checked:** what `common_gid` changes for people who hide their picture, how many queries it takes to get a 429 or how long the block lasts, and a location received from a phone.
