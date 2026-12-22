# Monta una API de WhatsApp en Amazon EKS (Kubernetes en AWS)

> Corre wasape, la API de WhatsApp de código abierto, en un clúster EKS Auto Mode con RDS para PostgreSQL, dos pods que se relevan entre sí y HTTPS.

Te conviene si tus sistemas ya viven en Kubernetes o si quieres wasape al lado de ellos. Si no, [Fargate](https://wasape.com/es/guias/aws-ecs/) da menos trabajo.

**Necesitas** la [AWS CLI](https://docs.aws.amazon.com/cli/latest/userguide/getting-started-install.html), [eksctl](https://docs.aws.amazon.com/eks/latest/eksctl/installation.html) 0.195 o más nuevo, kubectl y un dominio.

## Crea el clúster

```sh
export AWS_REGION=us-east-1
eksctl create cluster --name=wasape --enable-auto-mode      # unos 15 minutos
```

Auto Mode se encarga de las máquinas y del balanceador. Si ya tienes un clúster, salta este paso.

## Crea la base de datos

En la red del mismo clúster, en sus subredes privadas:

```sh
VPC=$(aws eks describe-cluster --name wasape --query cluster.resourcesVpcConfig.vpcId --output text)
CIDR=$(aws ec2 describe-vpcs --vpc-ids $VPC --query 'Vpcs[0].CidrBlock' --output text)
SUBNETS=($(aws ec2 describe-subnets --filters Name=vpc-id,Values=$VPC \
  Name=tag-key,Values=kubernetes.io/role/internal-elb --query 'Subnets[].SubnetId' --output text))
aws rds create-db-subnet-group --db-subnet-group-name wasape \
  --db-subnet-group-description wasape --subnet-ids "${SUBNETS[@]}"

DB_SG=$(aws ec2 create-security-group --group-name wasape-db --description "wasape database" \
  --vpc-id $VPC --query GroupId --output text)
aws ec2 authorize-security-group-ingress --group-id $DB_SG --protocol tcp --port 5432 --cidr $CIDR

DB_PASSWORD=$(openssl rand -hex 24)
aws rds create-db-instance --db-instance-identifier wasape \
  --engine postgres --db-instance-class db.t4g.micro \
  --allocated-storage 20 --storage-type gp3 --storage-encrypted \
  --db-name wasape --master-username wasape --master-user-password $DB_PASSWORD \
  --backup-retention-period 7 --no-publicly-accessible \
  --db-subnet-group-name wasape --vpc-security-group-ids $DB_SG
aws rds wait db-instance-available --db-instance-identifier wasape
DB_HOST=$(aws rds describe-db-instances --db-instance-identifier wasape \
  --query 'DBInstances[0].Endpoint.Address' --output text)
```

## Instala wasape

```sh
WASAPE_API_KEY=$(openssl rand -hex 24)
WASAPE_ENCRYPTION_KEY=$(openssl rand -base64 32)
kubectl create secret generic wasape \
  --from-literal=WASAPE_API_KEY="$WASAPE_API_KEY" \
  --from-literal=WASAPE_ENCRYPTION_KEY="$WASAPE_ENCRYPTION_KEY" \
  --from-literal=WASAPE_DATABASE_URL="postgres://wasape:$DB_PASSWORD@$DB_HOST:5432/wasape?sslmode=require"

kubectl apply -f https://raw.githubusercontent.com/jeronimotech/wasape/main/deploy/kubernetes/wasape.yaml
kubectl rollout status deployment/wasape
```

> **Guarda una copia de las dos llaves en un lugar seguro.** Sin `WASAPE_ENCRYPTION_KEY` la base de datos no se puede leer, y habría que vincular otra vez todos los números.

[El manifiesto](https://github.com/jeronimotech/wasape/blob/main/deploy/kubernetes/wasape.yaml) corre dos pods, sin root y con el disco en solo lectura. Cada número corre en un pod a la vez. Los pods se encuentran por medio de la base de datos, le pasan las peticiones al que tiene el número y se relevan si uno falla. Si usas políticas de red, permite el puerto 8080 entre ellos.

## Ábrelo a internet, con HTTPS

Pide un certificado para tu dominio. AWS te da un registro DNS para probar que el dominio es tuyo; agrégalo y espera a que emita el certificado.

```sh
DOMAIN=wasape.example.com
CERT=$(aws acm request-certificate --domain-name $DOMAIN --validation-method DNS --query CertificateArn --output text)
aws acm describe-certificate --certificate-arn $CERT \
  --query 'Certificate.DomainValidationOptions[0].ResourceRecord'
aws acm wait certificate-validated --certificate-arn $CERT

kubectl apply -f - <<END
apiVersion: eks.amazonaws.com/v1
kind: IngressClassParams
metadata: {name: alb}
spec:
  scheme: internet-facing
  certificateARNs: ["$CERT"]
---
apiVersion: networking.k8s.io/v1
kind: IngressClass
metadata: {name: alb}
spec:
  controller: eks.amazonaws.com/alb
  parameters: {apiGroup: eks.amazonaws.com, kind: IngressClassParams, name: alb}
---
apiVersion: networking.k8s.io/v1
kind: Ingress
metadata:
  name: wasape
  annotations:
    alb.ingress.kubernetes.io/listen-ports: '[{"HTTPS": 443}]'
spec:
  ingressClassName: alb
  rules:
    - host: $DOMAIN
      http:
        paths:
          - {path: /, pathType: Prefix, backend: {service: {name: wasape, port: {number: 80}}}}
END
kubectl get ingress wasape
```

Apunta tu dominio, con un registro CNAME, a la dirección de la columna `ADDRESS`.

## Vincula tu primer número

Abre `https://TU_DIRECCION/panel` y entra con tu `WASAPE_API_KEY`. Agrega un número y escanea el código QR, o vincúlalo con el número de teléfono si WhatsApp está en ese mismo celular.

También puedes hacerlo con la API:

```sh
URL=https://TU_DIRECCION
H="Authorization: Bearer $WASAPE_API_KEY"
curl -X POST $URL/v1/instances -H "$H" -H 'Content-Type: application/json' -d '{"name": "ventas"}'
# Con el "id" que devuelve:
curl -X POST $URL/v1/instances/$ID/link-code -H "$H" -H 'Content-Type: application/json' \
  -d '{"phone": "+57 300 123 4567"}'
# Ya vinculado:
curl -X POST $URL/v1/instances/$ID/messages -H "$H" -H 'Content-Type: application/json' \
  -d '{"type": "text", "to": "+57 300 765 4321", "text": "Hola desde wasape"}'
```

Lo demás está en la [referencia de la API](https://wasape.com/docs/api/) (en inglés).

> **Antes de vincular un número:** wasape no tiene relación con WhatsApp ni con Meta, y WhatsApp puede bloquear números que usan clientes no oficiales. Empieza con uno que puedas perder y escribe solo a quien espera tu mensaje.

## Actualiza

```sh
kubectl rollout restart deployment/wasape
```

Un pod nuevo arranca antes de que salga uno viejo, y el viejo entrega sus números. En producción pon en el manifiesto una [versión publicada](https://github.com/jeronimotech/wasape/pkgs/container/wasape) en lugar de `latest`, para decidir tú cuándo actualizar.

## Bórralo todo

Borra primero el Ingress, para que se vaya su balanceador. Después la base de datos, y al final el clúster.

```sh
kubectl delete ingress wasape && kubectl delete ingressclass alb && kubectl delete ingressclassparams alb
aws rds delete-db-instance --db-instance-identifier wasape --final-db-snapshot-identifier wasape-final
aws rds wait db-instance-deleted --db-instance-identifier wasape
aws rds delete-db-subnet-group --db-subnet-group-name wasape
aws ec2 delete-security-group --group-id $DB_SG
eksctl delete cluster --name=wasape
```

---

Cómo comprobamos esto: Corrimos el manifiesto de wasape en un clúster de Kubernetes con Postgres. Los comandos de AWS los revisamos contra su documentación en diciembre de 2026, pero no los corrimos de principio a fin en una cuenta de AWS.
