package subscriptions

const topicCancelled = "subscription.cancelled"

type Service struct {
	store     Store
	publisher Publisher
}

func NewService(store Store, publisher Publisher) *Service {
	return &Service{store: store, publisher: publisher}
}

func (s *Service) Cancel(id string) error {
	subscription, err := s.store.Get(id)
	if err != nil {
		return err
	}
	if subscription.Status != StatusActive {
		return ErrNotActive
	}
	subscription.Status = StatusCancelled
	if err := s.store.Put(subscription); err != nil {
		return err
	}
	return s.publisher.Publish(topicCancelled, SubscriptionCancelled{SubscriptionID: id})
}
