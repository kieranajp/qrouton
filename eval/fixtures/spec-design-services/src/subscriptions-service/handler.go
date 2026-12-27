package subscriptions

import (
	"errors"
	"net/http"
)

type Handler struct {
	service *Service
}

func NewHandler(service *Service) *Handler {
	return &Handler{service: service}
}

func (h *Handler) Routes() *http.ServeMux {
	mux := http.NewServeMux()
	mux.HandleFunc("POST /subscriptions/{id}/cancel", h.cancel)
	return mux
}

func (h *Handler) cancel(w http.ResponseWriter, r *http.Request) {
	err := h.service.Cancel(r.PathValue("id"))
	switch {
	case errors.Is(err, ErrNotActive):
		http.Error(w, err.Error(), http.StatusConflict)
	case err != nil:
		http.Error(w, err.Error(), http.StatusInternalServerError)
	default:
		w.WriteHeader(http.StatusNoContent)
	}
}
