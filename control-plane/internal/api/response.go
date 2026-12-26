package api

import "net/http"

// noStore marks a response as carrying secret or sensitive data that caches
// must not keep. It must be called before writing the response.
func noStore(w http.ResponseWriter) {
	w.Header().Set("Cache-Control", "no-store")
}
