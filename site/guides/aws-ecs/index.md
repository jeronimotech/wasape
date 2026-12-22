# Deploy a WhatsApp API on AWS without servers (ECS Express Mode and Fargate)

> Run wasape, the open-source WhatsApp API, on AWS Fargate with ECS Express Mode, RDS for PostgreSQL, HTTPS and two tasks that take over from each other.

ECS Express Mode runs the container on Fargate and sets up the load balancer, the HTTPS address and the logs. You manage no servers. It is also what AWS recommends instead of App Runner, which no longer takes new customers.

**You need** the [AWS CLI](https://docs.aws.amazon.com/cli/latest/userguide/getting-started-install.html) 2.34 or newer, signed in with permission to create roles, and a default VPC in your region.

**Why not Lambda?** wasape keeps a connection to WhatsApp open all the time, so it needs a process that never sleeps. Fargate gives it one.

## 1. Create the database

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
aws rds wait db-instance-available --db-instance-identifier wasape   # several minutes
DB_HOST=$(aws rds describe-db-instances --db-instance-identifier wasape \
  --query 'DBInstances[0].Endpoint.Address' --output text)
```

Only machines inside your VPC can reach it.

## 2. Store the secrets

```sh
WASAPE_API_KEY=$(openssl rand -hex 24)
WASAPE_ENCRYPTION_KEY=$(openssl rand -base64 32)
put() { aws ssm put-parameter --type SecureString --name "/wasape/$1" --value "$2"; }
put API_KEY "$WASAPE_API_KEY"
put ENCRYPTION_KEY "$WASAPE_ENCRYPTION_KEY"
put DATABASE_URL "postgres://wasape:$DB_PASSWORD@$DB_HOST:5432/wasape?sslmode=require"
```

> **Keep a copy of both keys somewhere safe.** Without `WASAPE_ENCRYPTION_KEY`, the database cannot be read and every number has to be linked again.

## 3. Create the roles

One lets ECS start the container and read those secrets. The other lets it manage the load balancer.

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

## 4. Create the service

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

Two tasks are enough for the service to go on if one fails. More tasks do not speed up numbers that are already running, so scaling by CPU does not help here.

## 5. Let the tasks reach each other

Each number runs in one task, which answers for it. When a request lands on the other task, it passes the request on, so the two must be able to talk:

```sh
SG=$(aws ecs describe-express-gateway-service --service-arn $SERVICE \
  --query 'service.activeConfigurations[0].networkConfiguration.securityGroups[0]' --output text)
aws ec2 authorize-security-group-ingress --group-id $SG --protocol tcp --port 8080 --source-group $SG
```

Without this rule, some requests answer `503 moving`.

Your address:

```sh
aws ecs describe-express-gateway-service --service-arn $SERVICE \
  --query 'service.activeConfigurations[0].ingressPaths[0].endpoint' --output text
```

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

The rest is in the [API reference](https://wasape.com/docs/api/).

> **Before you link a number:** wasape is not affiliated with WhatsApp or Meta, and WhatsApp can ban numbers that use unofficial clients. Start with one you can afford to lose, and write only to people who expect it.

## Update

`aws ecs update-express-gateway-service --service-arn $SERVICE --primary-container file://container.json` starts new tasks with the current image. The ones that leave hand their numbers over first. In production, replace `latest` with a [published version](https://github.com/jeronimotech/wasape/pkgs/container/wasape), so that you choose when to update.

## Remove everything

```sh
aws ecs delete-express-gateway-service --service-arn $SERVICE
aws rds delete-db-instance --db-instance-identifier wasape --final-db-snapshot-identifier wasape-final
```

Then delete the `/wasape/` parameters, the two roles and the `wasape-db` security group.

---

How we checked this: Commands were checked against the AWS CLI 2.34 and the AWS documentation in December 2026. We have not run this guide from start to end on an AWS account.
