---
path: guides/aws-eks
title: Deploy a WhatsApp API on Amazon EKS (Kubernetes on AWS)
short: AWS, Kubernetes
description: Run wasape, the open-source WhatsApp API, on an EKS Auto Mode cluster with RDS for PostgreSQL, two pods that take over from each other, and HTTPS.
checked: We ran the wasape manifest on a Kubernetes cluster with Postgres. The AWS commands were checked against the AWS documentation in December 2026, but not run from start to end on an AWS account.
---
This suits you if your systems already live in Kubernetes, or if you want wasape next to them. If not, [Fargate](/guides/aws-ecs/) has less to look after.

**You need** the [AWS CLI](https://docs.aws.amazon.com/cli/latest/userguide/getting-started-install.html), [eksctl](https://docs.aws.amazon.com/eks/latest/eksctl/installation.html) 0.195 or newer, kubectl, and a domain.

## Create the cluster

```sh
export AWS_REGION=us-east-1
eksctl create cluster --name=wasape --enable-auto-mode      # about 15 minutes
```

Auto Mode looks after the machines and the load balancer. If you already have a cluster, skip this step.

## Create the database

In the cluster's own network, on its private subnets:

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

{{k8s-apply}}

## Open it to the internet, with HTTPS

Ask for a certificate for your domain. AWS gives you a DNS record to prove the domain is yours; add it and wait for the certificate to be issued.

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

Point your domain, with a CNAME record, to the address in the `ADDRESS` column.

{{first-number}}

{{k8s-update}}

## Remove everything

Delete the Ingress first, so that its load balancer goes too. Then the database, and the cluster last.

```sh
kubectl delete ingress wasape && kubectl delete ingressclass alb && kubectl delete ingressclassparams alb
aws rds delete-db-instance --db-instance-identifier wasape --final-db-snapshot-identifier wasape-final
aws rds wait db-instance-deleted --db-instance-identifier wasape
aws rds delete-db-subnet-group --db-subnet-group-name wasape
aws ec2 delete-security-group --group-id $DB_SG
eksctl delete cluster --name=wasape
```
