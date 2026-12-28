---
marp: true
---

# Webhooks that keep trying

<!-- _class: title -->

How retries work from January

<!-- Ten minutes, with questions at the end. Everyone here has had to explain a missing webhook to a merchant. -->

---

## What was wrong

- We sent each webhook **once**
- If the merchant’s server was down, the event was gone
- Support sent the lost ones again by hand

<p class="note">143 lost in November, that we know of.</p>

<!--
Start with what it was like for merchants. They usually noticed before we did, because an order looked unpaid on their side.

143 is only the ones someone complained about.
-->

---

<!-- _class: statement -->

# One bad minute lost the event.

We never tried again.

<!-- Pause here. -->

---

## What happens now

```d2
direction: right
event: Event
send: Send
queue: "Queue\nwaits its turn" {class: accent}
merchant: Merchant
stop: "Give up\nand alert us"
event -> send
send -> merchant: delivered
send -> queue: failed
queue -> send: try again
queue -> stop: 8 failures
```

<!--
Follow one event through. It is sent, the merchant’s server is down, and it goes into the queue. After eight failures we stop and someone on our side gets an alert.

If people ask why eight: that takes about half an hour, and most outages are shorter.
-->

---

## How long we wait

| Attempt | Wait before it |
| --- | ---: |
| First | None |
| Second | 30 seconds |
| Third to seventh | Twice as long each time |
| Eighth, the last | 10 minutes at most |

<!-- The wait doubles so we don’t hammer a server that is just coming back. -->

---

## Every attempt is signed

<div class="cols wide-left"><div>

```go
sig := sign(event.ID, secret)
req.Header.Set("Signature", sig)
return client.Do(req)
```

</div><div>

The ID stays the same on every attempt, so merchants can ignore repeats.

</div></div>

<!-- The signature uses the event’s ID, which never changes. Mention the docs page for merchants. -->

---

## Three parts

<div class="cards">
<div><h3>Sender</h3>Tries once and reports what happened</div>
<div class="accent"><h3>Queue</h3>Holds failed events until it’s time to try again</div>
<div><h3>Replay job</h3>Sends everything from a chosen hour again</div>
</div>

<p class="note">The queue is the new part.</p>

<!-- Only the queue is new. The sender and the replay job were already there. -->

---

## What to know

<div class="callout note">Merchants don’t need to change anything.</div>
<div class="callout good">Staging has run for a week without losing one.</div>
<div class="callout warn">An event can arrive twice. Check the ID.</div>

<!-- The last one matters most. If the merchant’s reply gets lost, we send the event again, and they see it twice. -->

---

## Friday’s test

<figure class="shot">
<img src="board.png" alt="Webhooks waiting to be sent again, rising at nine and clearing by ten">
<figcaption>We switched one merchant off for 20 minutes. All 61 events arrived.</figcaption>
</figure>

<!-- This was staging, running on a copy of live traffic. We switched one merchant off to see what would happen. -->

---

<!-- _class: alt -->

## Before we turn it on

- Merge the retry change
- Try it with one merchant for a day
- Tell support what the new alert means
