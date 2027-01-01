package github

import (
	"context"
	"errors"
	"net/http"
	"reflect"
	"testing"
)

// Catches an organisation that restricts access hiding the ones that don't.
func TestAccountsKeepsTheOthersWhenOneOrganisationIsHidden(t *testing.T) {
	client := graphQLServer(t, answer(http.StatusOK, nil, `{"data":{"viewer":{"login":"octo",
		"repositories":{"totalCount":17,"nodes":[{"name":"dotfiles"},null]},
		"organizations":{"nodes":[null,{"login":"harbour","repositories":{"totalCount":42,"nodes":[{"name":"payments-api"},{"name":"infra"}]}}]}}},
		"errors":[{"type":"FORBIDDEN","message":"SAML","path":["viewer","organizations","nodes",0]}]}`))
	login, accounts, err := Accounts(context.Background(), client, "token")
	if err != nil {
		t.Fatal(err)
	}
	want := []Account{
		{Name: "harbour", Repositories: 42, Names: []string{"payments-api", "infra"}},
		{Name: "octo", Repositories: 17, Names: []string{"dotfiles"}},
	}
	if login != "octo" || !reflect.DeepEqual(accounts, want) {
		t.Fatalf("Accounts() = %q, %+v", login, accounts)
	}
}

// Catches a refused or half-answered query reading as an account with no organisations.
func TestAccountsReportsAFailedRequest(t *testing.T) {
	for name, tc := range map[string]struct {
		status int
		body   string
		want   error
	}{
		"bad gateway":      {http.StatusBadGateway, `{}`, ErrUnexpectedStatus},
		"rejected":         {http.StatusUnauthorized, `{}`, ErrTokenRejected},
		"no viewer":        {http.StatusOK, `{"data":null,"errors":[{"message":"boom"}]}`, ErrQuery},
		"no organisations": {http.StatusOK, `{"data":{"viewer":{"login":"octo","organizations":null}},"errors":[{"message":"scope"}]}`, ErrQuery},
	} {
		client := graphQLServer(t, answer(tc.status, nil, tc.body))
		if _, accounts, err := Accounts(context.Background(), client, "token"); !errors.Is(err, tc.want) || accounts != nil {
			t.Fatalf("%s: accounts = %v, err = %v", name, accounts, err)
		}
	}
}
