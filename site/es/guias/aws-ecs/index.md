# Monta una API de WhatsApp en AWS sin servidores (ECS Express Mode y Fargate)

> Corre wasape, la API de WhatsApp de código abierto, en AWS Fargate con ECS Express Mode, RDS para PostgreSQL, HTTPS y dos tareas que se relevan entre sí.

ECS Express Mode corre el contenedor en Fargate y monta el balanceador, la dirección HTTPS y los registros. No administras servidores. Es también lo que AWS recomienda en lugar de App Runner, que ya no recibe clientes nuevos.

**Necesitas** la [AWS CLI](https://docs.aws.amazon.com/cli/latest/userguide/getting-started-install.html) 2.34 o más nueva, con permiso para crear roles, y una VPC predeterminada en tu región.

**¿Por qué no Lambda?** wasape mantiene abierta una conexión con WhatsApp todo el tiempo, así que necesita un proceso que nunca duerma. Fargate se lo da.

## 1. Crea la base de datos

```sh
export AWS_REGION=us-east-1
VPC=$(aws ec2 describe-vpcs --filters Name=is-default,Values=true --query 'Vpcs[0].VpcId' --output text)
CIDR=$(aws ec2 describe-vpcs --vpc-ids $VPC --query 'Vpcs[0].CidrBlock' --output text)

DB_SG=$(aws ec2 create-security-group --group-name wasape-db --description "wasape database" \
  --vpc-id $VPC --query GroupId --output text)
aws ec2 authorize-security-group-ingress --group-id $DB_SG --protocol tcp --port 5432 --cidr $CIDR

DB_PASSWORD=$(openssl rand -hex 24)
aws rds create-db-instance --db-instance-identifier wasape \
  --engine postgres --db-instance-class db.t4g.micro \
  --allocated-storage 20 --storage-type gp3 --storage-encrypted \
  --db-name wasape --master-username wasape --master-user-password $DB_PASSWORD \
  --backup-retention-period 7 --no-publicly-accessible --vpc-security-group-ids $DB_SG
aws rds wait db-instance-available --db-instance-identifier wasape   # varios minutos
DB_HOST=$(aws rds describe-db-instances --db-instance-identifier wasape \
  --query 'DBInstances[0].Endpoint.Address' --output text)
```

Solo se puede llegar a ella desde dentro de tu VPC.

## 2. Guarda los secretos

```sh
WASAPE_API_KEY=$(openssl rand -hex 24)
WASAPE_ENCRYPTION_KEY=$(openssl rand -base64 32)
put() { aws ssm put-parameter --type SecureString --name "/wasape/$1" --value "$2"; }
put API_KEY "$WASAPE_API_KEY"
put ENCRYPTION_KEY "$WASAPE_ENCRYPTION_KEY"
put DATABASE_URL "postgres://wasape:$DB_PASSWORD@$DB_HOST:5432/wasape?sslmode=require"
```

> **Guarda una copia de las dos llaves en un lugar seguro.** Sin `WASAPE_ENCRYPTION_KEY` la base de datos no se puede leer, y habría que vincular otra vez todos los números.

## 3. Crea los roles

Uno le permite a ECS arrancar el contenedor y leer esos secretos. El otro, administrar el balanceador.

```sh
trust() { echo '{"Version":"2012-10-17","Statement":[{"Effect":"Allow","Principal":{"Service":"'$1'"},"Action":"sts:AssumeRole"}]}'; }
MANAGED=arn:aws:iam::aws:policy/service-role

aws iam create-role --role-name wasapeExecution --assume-role-policy-document "$(trust ecs-tasks.amazonaws.com)"
aws iam attach-role-policy --role-name wasapeExecution --policy-arn $MANAGED/AmazonECSTaskExecutionRolePolicy
aws iam put-role-policy --role-name wasapeExecution --policy-name wasape-secrets --policy-document \
  '{"Version":"2012-10-17","Statement":[{"Effect":"Allow","Action":"ssm:GetParameters","Resource":"arn:aws:ssm:*:*:parameter/wasape/*"}]}'

aws iam create-role --role-name wasapeInfrastructure --assume-role-policy-document "$(trust ecs.amazonaws.com)"
aws iam attach-role-policy --role-name wasapeInfrastructure \
  --policy-arn $MANAGED/AmazonECSInfrastructureRoleforExpressGatewayServices
```

## 4. Crea el servicio

```sh
ACCOUNT=$(aws sts get-caller-identity --query Account --output text)
cat > container.json <<END
{
  "image": "ghcr.io/jeronimotech/wasape:latest",
  "containerPort": 8080,
  "environment": [
    {"name": "WASAPE_ADDR", "value": "0.0.0.0:8080"},
    {"name": "WASAPE_PUBLIC_URLS_ONLY", "value": "1"}
  ],
  "secrets": [
    {"name": "WASAPE_API_KEY", "valueFrom": "arn:aws:ssm:$AWS_REGION:$ACCOUNT:parameter/wasape/API_KEY"},
    {"name": "WASAPE_ENCRYPTION_KEY", "valueFrom": "arn:aws:ssm:$AWS_REGION:$ACCOUNT:parameter/wasape/ENCRYPTION_KEY"},
    {"name": "WASAPE_DATABASE_URL", "valueFrom": "arn:aws:ssm:$AWS_REGION:$ACCOUNT:parameter/wasape/DATABASE_URL"}
  ]
}
END
aws ecs create-cluster --cluster-name wasape
SERVICE=$(aws ecs create-express-gateway-service --service-name wasape --cluster wasape \
  --primary-container file://container.json \
  --execution-role-arn arn:aws:iam::$ACCOUNT:role/wasapeExecution \
  --infrastructure-role-arn arn:aws:iam::$ACCOUNT:role/wasapeInfrastructure \
  --health-check-path /health --cpu 512 --memory 1024 \
  --scaling-target minTaskCount=2,maxTaskCount=2 \
  --query service.serviceArn --output text)
```

Con dos tareas el servicio sigue si una falla. Agregar más no acelera los números que ya están corriendo, así que escalar por CPU no ayuda aquí.

## 5. Permite que las tareas se hablen

Cada número corre en una sola tarea, que responde por él. Si una petición cae en la otra, esta se la pasa, y para eso tienen que alcanzarse:

```sh
SG=$(aws ecs describe-express-gateway-service --service-arn $SERVICE \
  --query 'service.activeConfigurations[0].networkConfiguration.securityGroups[0]' --output text)
aws ec2 authorize-security-group-ingress --group-id $SG --protocol tcp --port 8080 --source-group $SG
```

Sin esta regla, algunas peticiones responden `503 moving`.

Tu dirección:

```sh
aws ecs describe-express-gateway-service --service-arn $SERVICE \
  --query 'service.activeConfigurations[0].ingressPaths[0].endpoint' --output text
```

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

`aws ecs update-express-gateway-service --service-arn $SERVICE --primary-container file://container.json` arranca tareas nuevas con la imagen actual. Las que salen entregan antes sus números. En producción cambia `latest` por una [versión publicada](https://github.com/jeronimotech/wasape/pkgs/container/wasape), para decidir tú cuándo actualizar.

## Bórralo todo

```sh
aws ecs delete-express-gateway-service --service-arn $SERVICE
aws rds delete-db-instance --db-instance-identifier wasape --final-db-snapshot-identifier wasape-final
```

Después borra los parámetros `/wasape/`, los dos roles y el grupo de seguridad `wasape-db`.

---

Cómo comprobamos esto: Revisamos los comandos contra la AWS CLI 2.34 y la documentación de AWS en diciembre de 2026. No hemos corrido esta guía de principio a fin en una cuenta de AWS.
