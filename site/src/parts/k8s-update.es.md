## Actualiza

```sh
kubectl rollout restart deployment/wasape
```

Un pod nuevo arranca antes de que salga uno viejo, y el viejo entrega sus números. En producción pon en el manifiesto una [versión publicada](https://github.com/jeronimotech/wasape/pkgs/container/wasape) en lugar de `latest`, para decidir tú cuándo actualizar.
