package api

import "net/http"

// WriteExclusionError answers a store error as the exclusion handlers do.
func WriteExclusionError(w http.ResponseWriter, err error) {
	(&server{}).exclusionErr(w, err, "")
}
