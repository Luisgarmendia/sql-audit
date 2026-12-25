package api

import (
	"net/http"
	"strconv"
	"strings"

	"github.com/sqlaudit/control-plane/internal/store"
)

const maxDeliveriesPageSize = 500

type deliveryResponse struct {
	ID          string  `json:"id"`
	ChannelID   *string `json:"channel_id"`
	ChannelName *string `json:"channel_name"`
	Source      string  `json:"source"`
	SourceID    string  `json:"source_id"`
	Status      string  `json:"status"`
	Category    string  `json:"category"`
	Message     string  `json:"message"`
	Attempts    int     `json:"attempts"`
	CreatedAt   string  `json:"created_at"`
}

type deliveriesResponse struct {
	Items []deliveryResponse `json:"items"`
	Total int                `json:"total"`
}

func toDeliveryResponse(d store.NotificationDelivery) deliveryResponse {
	out := deliveryResponse{ID: d.ID, Source: d.Source, SourceID: d.SourceID, Status: d.Status,
		Category: d.Category, Message: d.Message, Attempts: d.Attempts, CreatedAt: formatTime(d.CreatedAt)}
	if d.ChannelID != "" {
		out.ChannelID = &d.ChannelID
		out.ChannelName = &d.ChannelName
	}
	return out
}

// handleNotificationDeliveries serves GET /api/notification-deliveries: the
// delivery history, newest first. Filters: status (sent|failed|suppressed),
// channel_id, source (alarm|health|test|report); limit (default 50, max 500) and
// offset page through the matches, and total counts them all.
func (s *server) handleNotificationDeliveries(w http.ResponseWriter, r *http.Request) {
	if !requireGET(w, r) {
		return
	}
	q := r.URL.Query()
	f := store.DeliveryFilter{ChannelID: strings.TrimSpace(q.Get("channel_id"))}
	switch v := q.Get("status"); v {
	case "", store.DeliverySent, store.DeliveryFailed, store.DeliverySuppressed:
		f.Status = v
	default:
		writeError(w, http.StatusBadRequest, "status must be sent, failed or suppressed")
		return
	}
	switch v := q.Get("source"); v {
	case "", store.DeliverySourceAlarm, store.DeliverySourceHealth, store.DeliverySourceTest, store.DeliverySourceReport:
		f.Source = v
	default:
		writeError(w, http.StatusBadRequest, "source must be alarm, health, test or report")
		return
	}
	if v := q.Get("limit"); v != "" {
		n, err := strconv.Atoi(v)
		if err != nil || n <= 0 || n > maxDeliveriesPageSize {
			writeError(w, http.StatusBadRequest, "limit must be an integer from 1 to 500")
			return
		}
		f.Limit = n
	}
	if v := q.Get("offset"); v != "" {
		n, err := strconv.Atoi(v)
		if err != nil || n < 0 {
			writeError(w, http.StatusBadRequest, "offset must be a non-negative integer")
			return
		}
		f.Offset = n
	}
	items, total, err := s.store.ListNotificationDeliveries(r.Context(), f)
	if err != nil {
		s.internalError(w, "list notification deliveries failed", err)
		return
	}
	out := make([]deliveryResponse, 0, len(items))
	for _, d := range items {
		out = append(out, toDeliveryResponse(d))
	}
	writeJSON(w, http.StatusOK, deliveriesResponse{Items: out, Total: total})
}
