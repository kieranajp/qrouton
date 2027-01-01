package github

import (
	"context"
	"errors"
	"fmt"
	"net/http"
)

// Account is an owner the token can see, with how many repositories it has and
// its most recently pushed ones by name.
type Account struct {
	Name         string
	Repositories int
	Names        []string
}

type accountNode struct {
	Login        string `json:"login"`
	Repositories struct {
		TotalCount int `json:"totalCount"`
		Nodes      []*struct {
			Name string `json:"name"`
		} `json:"nodes"`
	} `json:"repositories"`
}

func (n *accountNode) account() Account {
	account := Account{Name: n.Login, Repositories: n.Repositories.TotalCount}
	for _, repo := range n.Repositories.Nodes {
		if repo != nil {
			account.Names = append(account.Names, repo.Name)
		}
	}
	return account
}

// Accounts lists the token's organisations, then its own account last. GitHub
// answers null for an organisation that restricts access, and that one is left out.
func Accounts(ctx context.Context, client *http.Client, token string) (string, []Account, error) {
	var data struct {
		Viewer *struct {
			accountNode
			Organizations *struct {
				Nodes []*accountNode `json:"nodes"`
			} `json:"organizations"`
		} `json:"viewer"`
	}
	errs, err := GraphQL(ctx, client, token, accountsQuery, nil, &data)
	if err != nil {
		return "", nil, fmt.Errorf("github: listing accounts: %w", err)
	}
	if data.Viewer == nil || data.Viewer.Login == "" || data.Viewer.Organizations == nil {
		failures := []error{ErrQuery}
		for _, e := range errs {
			failures = append(failures, errors.New(e.Message))
		}
		return "", nil, fmt.Errorf("github: listing accounts: %w", errors.Join(failures...))
	}
	accounts := []Account{}
	for _, org := range data.Viewer.Organizations.Nodes {
		if org != nil {
			accounts = append(accounts, org.account())
		}
	}
	return data.Viewer.Login, append(accounts, data.Viewer.account()), nil
}
