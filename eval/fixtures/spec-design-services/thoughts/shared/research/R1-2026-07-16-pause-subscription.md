---
kind: research
title: Pause a subscription
---

# Pause a subscription

## Summary

A customer can only cancel today, and cancelling is final. `subscriptions-service` owns a subscription's status. `billing-service` keeps its own schedule and learns about a cancellation from an event. A pause has to stop invoices until the customer resumes, so both services change.

## Who decides whether a subscription is active?

`subscriptions-service`. `Service.Cancel` moves `Status` from `active` to `cancelled` and rejects any other starting status (`service.go`). Nothing moves a subscription back to `active`.

## How does billing learn that a subscription stopped?

`Service.Cancel` publishes `SubscriptionCancelled` on `subscription.cancelled` after saving. `Biller.OnSubscriptionCancelled` sets `Schedule.Stopped`, and `RunDue` skips stopped schedules. The service saves before it publishes, so a failed publish leaves billing invoicing a cancelled subscription. Delivery is at least once and carries no ordering guarantee, so a pause and a resume can arrive in either order.

## What does the public API look like?

One action per route: `POST /subscriptions/{id}/cancel` answers 204, or 409 when the subscription is not active. It takes no body.

## Open Questions

- Whether a pause has an end date is a product choice nobody has made.
