package billing

// Schedule is when a subscription is next invoiced.
type Schedule struct {
	SubscriptionID string
	Stopped        bool
}

type Schedules interface {
	Get(subscriptionID string) (Schedule, error)
	Put(schedule Schedule) error
	Due() ([]Schedule, error)
}

type Biller struct {
	schedules Schedules
	invoice   func(subscriptionID string) error
}

func NewBiller(schedules Schedules, invoice func(string) error) *Biller {
	return &Biller{schedules: schedules, invoice: invoice}
}

func (b *Biller) RunDue() error {
	due, err := b.schedules.Due()
	if err != nil {
		return err
	}
	for _, schedule := range due {
		if schedule.Stopped {
			continue
		}
		if err := b.invoice(schedule.SubscriptionID); err != nil {
			return err
		}
	}
	return nil
}
