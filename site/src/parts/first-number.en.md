## Link your first number

Open `https://YOUR_ADDRESS/panel` and sign in with your `WASAPE_API_KEY`. Add a number and scan the QR code, or link it with its phone number if WhatsApp is on that same phone.

Or do it with the API:

```sh
URL=https://YOUR_ADDRESS
H="Authorization: Bearer $WASAPE_API_KEY"
curl -X POST $URL/v1/instances -H "$H" -H 'Content-Type: application/json' -d '{"name": "sales"}'
# With the "id" it returns:
curl -X POST $URL/v1/instances/$ID/link-code -H "$H" -H 'Content-Type: application/json' \
  -d '{"phone": "+57 300 123 4567"}'
# Once linked:
curl -X POST $URL/v1/instances/$ID/messages -H "$H" -H 'Content-Type: application/json' \
  -d '{"type": "text", "to": "+57 300 765 4321", "text": "Hello from wasape"}'
```

The rest is in the [API reference](/docs/api/).

> **Before you link a number:** wasape is not affiliated with WhatsApp or Meta, and WhatsApp can ban numbers that use unofficial clients. Start with one you can afford to lose, and write only to people who expect it.
