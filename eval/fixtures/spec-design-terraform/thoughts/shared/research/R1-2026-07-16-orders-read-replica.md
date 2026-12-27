---
kind: research
title: Orders read replica
---

# Orders read replica

## Summary

Analytics queries run against the orders primary and slow it down. They need a read replica. The database lives inside `modules/service` with the cluster, and the team wants it in a `modules/database` module of its own so that a replica is not an option on every service. The primary holds live orders and must survive the move.

## Where is the orders database defined?

`aws_db_instance.this` in `modules/service/main.tf`, at the state address `module.orders.aws_db_instance.this` in `orders.tfstate`. Its subnet group sits beside it. `stacks/orders` is the module's only caller. No `lifecycle` block or deletion protection guards the instance.

## Who reads the endpoint?

`stacks/orders` re-exports `database_endpoint`. `stacks/analytics` reads it through remote state and stores it in the `/analytics/orders-database` parameter, which the analytics jobs load at start. The stacks apply separately.

## What happens when a resource changes address?

Terraform plans a destroy and a create unless a `moved` block or a state move records the new address. The identifier `orders` is unique in the account, so a create before the destroy fails.

## Open Questions

None.
