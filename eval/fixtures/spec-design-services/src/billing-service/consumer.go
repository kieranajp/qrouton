package billing

import "encoding/json"

type subscriptionCancelled struct {
	SubscriptionID string `json:"subscription_id"`
}

func (b *Biller) OnSubscriptionCancelled(payload []byte) error {
	var event subscriptionCancelled
	if err := json.Unmarshal(payload, &event); err != nil {
		return err
	}
	schedule, err := b.schedules.Get(event.SubscriptionID)
	if err != nil {
		return err
	}
	schedule.Stopped = true
	return b.schedules.Put(schedule)
}
