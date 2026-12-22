# Deploy wasape: your own WhatsApp API on Docker, AWS, Azure or Google Cloud

> Step-by-step guides to run wasape, the open-source WhatsApp API, on your own server, on serverless containers or on Kubernetes, in AWS, Azure and Google Cloud.

wasape is one program and one database. It runs wherever a container runs, as long as it **stays on all the time**: it keeps a connection to WhatsApp open, and messages arrive through it.

**Do you use Claude Code?** See [how to control it from WhatsApp](https://wasape.com/guides/claude-code/).

## Which one

| Where | Serverless | Kubernetes |
|---|---|---|
| **AWS** | [ECS Express Mode with Fargate](https://wasape.com/guides/aws-ecs/) | [EKS](https://wasape.com/guides/aws-eks/) |
| **Azure** | [Container Apps](https://wasape.com/guides/azure-container-apps/) | [AKS](https://wasape.com/guides/azure-aks/) |
| **Google Cloud** | [Cloud Run](https://wasape.com/guides/google-cloud-run/) | [GKE Autopilot](https://wasape.com/guides/google-gke/) |
| **Any server** | [Docker Compose](https://wasape.com/guides/docker/): the simplest and cheapest | |

- **Starting out, or a few numbers:** [Docker](https://wasape.com/guides/docker/) on a small server.
- **You do not want to look after servers:** the serverless option of the cloud you already use.
- **It must go on if a machine fails:** [AWS Fargate](https://wasape.com/guides/aws-ecs/) or any Kubernetes. There, two servers take over from each other. On Cloud Run and Container Apps only one runs, and the platform restarts it if it fails.
- **You would rather not run it:** [wasape cloud](https://wasape.com/pricing/) is the same software, run by us.

## What every installation needs

- **A process that never sleeps.** That is why AWS Lambda, Azure Functions and Cloud Run functions do not work, and why every guide sets a minimum of one instance.
- **A database.** SQLite for a single server, or Postgres 14 or newer for one or several.
- **Two keys, made by you.** `WASAPE_API_KEY` opens the API. `WASAPE_ENCRYPTION_KEY` encrypts sessions and messages in the database.
- **HTTPS in front.** wasape speaks plain HTTP on port 8080 and leaves certificates to the platform. Its health check is `GET /health`.

## How much machine

One server with half a CPU and 512 MB to 1 GB of memory is a comfortable start. What limits sending is not the machine but the pace each number should keep: by default, up to 12 messages a minute and 1,000 a day, to look after the number.

## With an AI agent

Your coding agent can follow these guides: see [how to point it here](https://wasape.com/docs/agents/).
