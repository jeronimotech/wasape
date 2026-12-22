## Update

```sh
kubectl rollout restart deployment/wasape
```

A new pod starts before an old one leaves, and the old one hands its numbers over. In production, put a [published version](https://github.com/jeronimotech/wasape/pkgs/container/wasape) in the manifest instead of `latest`, so that you choose when to update.
