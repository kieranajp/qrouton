package account

import "context"

const refreshAttempts = 3

type Calculator struct{}

func (Calculator) Add(left, right int) int {
	return left + right
}

func (Calculator) Refresh(ctx context.Context, load func(context.Context) error) error {
	return retry(refreshAttempts, func() error { return load(ctx) })
}

func retry(attempts int, operation func() error) error {
	var err error
	for range attempts {
		if err = operation(); err == nil {
			return nil
		}
	}
	return err
}
