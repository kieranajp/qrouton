package subscriptions

import "errors"

var ErrNotActive = errors.New("subscription is not active")

type Status string

const (
	StatusActive    Status = "active"
	StatusCancelled Status = "cancelled"
)

type Subscription struct {
	ID         string
	CustomerID string
	Status     Status
}

type Store interface {
	Get(id string) (Subscription, error)
	Put(subscription Subscription) error
}

type SubscriptionCancelled struct {
	SubscriptionID string `json:"subscription_id"`
}

type Publisher interface {
	Publish(topic string, event any) error
}
