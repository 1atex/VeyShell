package main

import (
	"bytes"
	"crypto/sha256"
	"encoding/base64"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"testing"
)

// Keep the wire fixture independent of the parser and the disk format.
func deviceBook(tokens ...string) []byte {
	out := append([]byte("VSD2"), byte(len(tokens)))
	for i, token := range tokens {
		raw, _ := base64.RawURLEncoding.DecodeString(token)
		hash := sha256.Sum256(raw)
		out = append(out, bytes.Repeat([]byte{byte(i)}, 16)...)
		out = append(out, hash[:]...)
		out = append(out, bytes.Repeat([]byte{byte(i + 1)}, 72+104)...)
	}
	return append(out, blob...)
}

func deviceRequest(method, token, match string, data []byte) *http.Request {
	r := request(method, id, token, match, data)
	r.URL.Path = devicePrefix + id
	r.RequestURI = r.URL.Path
	return r
}

func TestDeviceMigrationAndRevocation(t *testing.T) {
	v := temporary(t, "", 1)
	owner, member, trusted := sample(20), sample(21), sample(22)
	book := deviceBook(owner, member, trusted)
	check(t, v, deviceRequest("PUT", bearer, "*", book), 428, "", nil)
	check(t, v, deviceRequest("PUT", bearer, etag(1), book), 404, "", nil)
	check(t, v, request("PUT", id, bearer, "*", blob), 201, etag(1), nil)
	check(t, v, deviceRequest("GET", bearer, "", nil), 404, "", nil)
	check(t, v, deviceRequest("DELETE", bearer, etag(1), nil), 404, "", nil)
	check(t, v, deviceRequest("PUT", member, etag(1), book), 404, "", nil)
	check(t, v, deviceRequest("PUT", bearer, etag(2), book), 412, "", nil)
	check(t, v, deviceRequest("PUT", bearer, etag(1), deviceBook(bearer)), 403, "", nil)
	check(t, v, deviceRequest("PUT", bearer, etag(1), deviceBook(owner, bearer)), 403, "", nil)
	check(t, v, request("GET", id, bearer, "", nil), 200, etag(1), blob)
	check(t, v, deviceRequest("PUT", bearer, etag(1), book), 200, etag(2), nil)
	for _, token := range []string{owner, member, trusted} {
		check(t, v, deviceRequest("GET", token, "", nil), 200, etag(2), book)
	}
	for _, token := range []string{owner, bearer, member} {
		check(t, v, request("GET", id, token, "", nil), 404, "", nil)
		check(t, v, request("PUT", id, token, "*", blob), 404, "", nil)
		check(t, v, request("PUT", id, token, etag(2), blob), 404, "", nil)
		check(t, v, request("DELETE", id, token, etag(2), nil), 404, "", nil)
	}
	check(t, v, deviceRequest("GET", bearer, "", nil), 404, "", nil)
	check(t, v, deviceRequest("PUT", bearer, etag(2), book), 404, "", nil)
	check(t, v, deviceRequest("PUT", owner, etag(2), deviceBook(member)), 403, "", nil)
	check(t, v, deviceRequest("PUT", member, etag(2), deviceBook(owner, member)), 403, "", nil)
	check(t, v, deviceRequest("DELETE", member, etag(2), nil), 403, "", nil)
	for _, offset := range []int{5 + 48, 5 + 120, 5 + 224 + 48, 5 + 224 + 120, 5 + 3*224 - 1} {
		changed := append([]byte(nil), book...)
		changed[offset] ^= 1
		check(t, v, deviceRequest("PUT", member, etag(2), changed), 403, "", nil)
	}
	updated := append(book, 42)
	check(t, v, deviceRequest("PUT", member, etag(2), updated), 200, etag(3), nil)
	check(t, v, deviceRequest("GET", owner, "", nil), 200, etag(3), updated)
	remaining := deviceBook(owner, trusted)
	check(t, v, deviceRequest("PUT", owner, etag(2), remaining), 412, "", nil)
	check(t, v, deviceRequest("PUT", owner, etag(3), remaining), 200, etag(4), nil)
	dir := v.dir.Name()
	if err := v.dir.Close(); err != nil {
		t.Fatal(err)
	}
	v = temporary(t, dir, 1)
	check(t, v, deviceRequest("GET", member, "", nil), 404, "", nil)
	check(t, v, deviceRequest("PUT", member, etag(3), updated), 404, "", nil)
	check(t, v, deviceRequest("DELETE", member, etag(4), nil), 404, "", nil)
	check(t, v, deviceRequest("GET", trusted, "", nil), 200, etag(4), remaining)
	check(t, v, deviceRequest("PUT", trusted, etag(4), append(remaining, 7)), 200, etag(5), nil)
	check(t, v, deviceRequest("DELETE", owner, etag(5), nil), 204, "", nil)
	check(t, v, deviceRequest("GET", owner, "", nil), 404, "", nil)
}

func TestDeviceFormat(t *testing.T) {
	v := temporary(t, "", 1)
	owner, member := sample(20), sample(21)
	check(t, v, request("PUT", id, bearer, "*", blob), 201, etag(1), nil)
	tokens := make([]string, 17)
	for i := range tokens {
		tokens[i] = sample(byte(20 + i))
	}
	single := deviceBook(owner)
	for _, b := range [][]byte{blob, deviceBook(), single[:len(single)-1], deviceBook(owner, owner), deviceBook(tokens...)} {
		check(t, v, deviceRequest("PUT", bearer, etag(1), b), 400, "", nil)
	}
	for _, edit := range []func([]byte){
		func(b []byte) { b[0] = 'X' },
		func(b []byte) { b[4] = 4 },
		func(b []byte) { b[5] = 1 },
		func(b []byte) { copy(b[5+224:], b[5:21]) },
		func(b []byte) { copy(b[5+448:], b[5+224:21+224]) },
		func(b []byte) { copy(b[21:], make([]byte, 32)) },
	} {
		b := deviceBook(owner, member, sample(22))
		edit(b)
		check(t, v, deviceRequest("PUT", bearer, etag(1), b), 400, "", nil)
	}
	full := deviceBook(tokens[:16]...)
	full = append(full, make([]byte, maxBytes-len(full))...)
	check(t, v, deviceRequest("PUT", bearer, etag(1), append(full, 0)), 413, "", nil)
	check(t, v, deviceRequest("PUT", bearer, etag(1), full), 200, etag(2), nil)
	check(t, v, deviceRequest("GET", tokens[15], "", nil), 200, etag(2), full)
	name := filepath.Join(v.dir.Name(), id)
	raw, err := os.ReadFile(name)
	if err != nil {
		t.Fatal(err)
	}
	raw[16] ^= 1 // owner hash mismatch in the local header
	if err := os.WriteFile(name, raw, 0600); err != nil {
		t.Fatal(err)
	}
	check(t, v, deviceRequest("GET", member, "", nil), 503, "", nil)
	check(t, v, deviceRequest("PUT", owner, etag(2), single), 503, "", nil)
}

func TestConcurrentRevokeAndMemberWrite(t *testing.T) {
	v := temporary(t, "", 1)
	owner, member := sample(20), sample(21)
	book, remaining := deviceBook(owner, member), deviceBook(owner)
	check(t, v, request("PUT", id, bearer, "*", blob), 201, etag(1), nil)
	check(t, v, deviceRequest("PUT", bearer, etag(1), book), 200, etag(2), nil)
	start := make(chan struct{})
	write := make(chan int, 1)
	go func() {
		<-start
		w := httptest.NewRecorder()
		v.ServeHTTP(w, deviceRequest("PUT", member, etag(2), append(book, 1)))
		write <- w.Code
	}()
	close(start)
	w := httptest.NewRecorder()
	v.ServeHTTP(w, deviceRequest("PUT", owner, etag(2), remaining))
	memberStatus := <-write
	rev := etag(3)
	switch {
	case w.Code == 200 && memberStatus == 404:
	case w.Code == 412 && memberStatus == 200:
		check(t, v, deviceRequest("PUT", owner, rev, remaining), 200, etag(4), nil)
		rev = etag(4)
	default:
		t.Fatalf("revoke=%d member=%d", w.Code, memberStatus)
	}
	check(t, v, deviceRequest("GET", member, "", nil), 404, "", nil)
	check(t, v, deviceRequest("GET", owner, "", nil), 200, rev, remaining)
}
