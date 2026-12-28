package main

import (
	"bytes"
	"crypto/sha256"
	"encoding/base64"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"
)

func sample(n byte) string { return base64.RawURLEncoding.EncodeToString(bytes.Repeat([]byte{n}, 32)) }

var (
	setupCode = sample(44)
	bearer    = sample(10)
	id        = sample(11)
	blob      = bytes.Repeat([]byte{9}, minBytes)
)

func temporary(t *testing.T, path string, limit int) *vault {
	t.Helper()
	if path == "" {
		path = t.TempDir()
		if err := os.Chmod(path, 0700); err != nil {
			t.Fatal(err)
		}
	}
	v, err := openVault(path, limit)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { v.dir.Close() })
	v.createHash = sha256.Sum256([]byte(setupCode))
	return v
}

func request(method, name, token, match string, data []byte) *http.Request {
	r := httptest.NewRequest(method, prefix+name, bytes.NewReader(data))
	if token != "" {
		r.Header.Set("Authorization", "Bearer "+token)
	}
	switch match {
	case "*":
		r.Header.Set("If-None-Match", "*")
		r.Header.Set("X-VeyShell-Create", setupCode)
	case "":
	default:
		r.Header.Set("If-Match", match)
	}
	return r
}

func check(t *testing.T, v *vault, r *http.Request, code int, tag string, data []byte) {
	t.Helper()
	w := httptest.NewRecorder()
	v.ServeHTTP(w, r)
	if w.Code != code || w.Header().Get("ETag") != tag || !bytes.Equal(w.Body.Bytes(), data) ||
		w.Header().Get("Cache-Control") != "private, no-store" {
		t.Fatalf("%s got %d etag %s len %d, want %d etag %s len %d", r.Method, w.Code, w.Header().Get("ETag"), w.Body.Len(), code, tag, len(data))
	}
}

func TestLifecycle(t *testing.T) {
	v := temporary(t, "", 1)
	check(t, v, request("GET", id, bearer, "", nil), 404, "", nil)
	check(t, v, request("PUT", id, bearer, etag(1), blob), 404, "", nil)
	check(t, v, request("PUT", id, bearer, "*", blob), 201, etag(1), nil)
	check(t, v, request("PUT", id, bearer, "*", blob), 412, "", nil)
	check(t, v, request("PUT", sample(33), bearer, "*", blob), 507, "", nil)
	for _, bad := range []*http.Request{
		request("GET", id, sample(12), "", nil),
		request("PUT", id, sample(12), etag(1), blob),
		request("PUT", id, sample(12), "*", blob),
		request("DELETE", id, sample(12), etag(1), nil),
	} {
		check(t, v, bad, 404, "", nil)
	}
	check(t, v, request("GET", id, bearer, "", nil), 200, etag(1), blob)
	data := bytes.Repeat([]byte{33}, maxBytes)
	check(t, v, request("PUT", id, bearer, etag(1), data), 200, etag(2), nil)
	check(t, v, request("PUT", id, bearer, etag(1), blob), 412, "", nil)
	check(t, v, request("DELETE", id, bearer, etag(1), nil), 412, "", nil)
	dir := v.dir.Name()
	if second, err := openVault(dir, 1); err == nil {
		second.dir.Close()
		t.Fatal("second writer lock missing")
	}
	if err := v.dir.Close(); err != nil {
		t.Fatal(err)
	}
	p := filepath.Join(dir, id)
	raw, err := os.ReadFile(p)
	if err != nil || bytes.Contains(raw, []byte(bearer)) || bytes.Contains(raw, bytes.Repeat([]byte{10}, 32)) {
		t.Fatal("storage check failed")
	}
	if err := os.WriteFile(filepath.Join(dir, tempPrefix+"orphan"), blob, 0600); err != nil {
		t.Fatal(err)
	}
	v = temporary(t, dir, 1)
	check(t, v, request("GET", id, bearer, "", nil), 200, etag(2), data)
	check(t, v, request("DELETE", id, bearer, etag(2), nil), 204, "", nil)
	check(t, v, request("GET", id, bearer, "", nil), 404, "", nil)
	if files, err := os.ReadDir(dir); err != nil || len(files) != 0 {
		t.Fatal("state not empty")
	}
	check(t, v, request("PUT", sample(33), bearer, "*", blob), 201, etag(1), nil)
}

func TestBadRequests(t *testing.T) {
	v := temporary(t, "", 1)
	check(t, v, request("POST", id, bearer, "", nil), 405, "", nil)
	for _, name := range []string{"", id + "?query", id + "=", id[1:], id[:42] + "B", strings.Repeat("/", 43), "%41" + id[1:], "../../example"} {
		check(t, v, request("GET", name, bearer, "", nil), 404, "", nil)
	}
	for _, bad := range []string{"", bearer + "=", bearer[:42], bearer[:42] + "B"} {
		check(t, v, request("GET", id, bad, "", nil), 401, "", nil)
	}
	r := request("GET", id, bearer, "", nil)
	r.Header.Add("Authorization", "Bearer "+bearer)
	check(t, v, r, 401, "", nil)
	for _, match := range []string{"", etag(0), `"01"`, `"1","2"`, `W/"1"`, "1", `"18446744073709551616"`} {
		check(t, v, request("PUT", id, bearer, match, blob), 428, "", nil)
		check(t, v, request("DELETE", id, bearer, match, nil), 428, "", nil)
	}
	check(t, v, request("DELETE", id, bearer, "*", nil), 428, "", nil)
	r = request("PUT", id, bearer, "*", blob)
	r.Header.Set("If-Match", etag(1))
	check(t, v, r, 428, "", nil)
	r = request("PUT", id, bearer, etag(1), blob)
	r.Header.Add("If-Match", etag(1))
	check(t, v, r, 428, "", nil)
	r = request("PUT", id, bearer, "*", blob)
	r.Header.Set("Content-Encoding", "gzip")
	check(t, v, r, 400, "", nil)
	check(t, v, request("PUT", id, bearer, "*", blob[1:]), 400, "", nil)
	r = request("PUT", id, bearer, "*", make([]byte, maxBytes+1))
	check(t, v, r, 413, "", nil)
	r.ContentLength = -1
	check(t, v, r, 413, "", nil)
	check(t, v, request("GET", id, bearer, "", nil), 404, "", nil)
}

func TestSimultaneousWriters(t *testing.T) {
	v := temporary(t, "", 1)
	for revision := 0; revision < 5; revision++ {
		var wg sync.WaitGroup
		results := make(chan int, 8)
		for i := 0; i < 8; i++ {
			wg.Add(1)
			go func(n byte) {
				defer wg.Done()
				match := etag(uint64(revision))
				if revision == 0 {
					match = "*"
				}
				w := httptest.NewRecorder()
				v.ServeHTTP(w, request("PUT", id, bearer, match, bytes.Repeat([]byte{n}, 10000)))
				results <- w.Code
			}(byte(i))
		}
		wg.Wait()
		close(results)
		ok := 0
		for code := range results {
			switch code {
			case 201, 200:
				ok++
			case 412:
			default:
				t.Fatal(code)
			}
		}
		if ok != 1 {
			t.Fatalf("%d accepted", ok)
		}
		w := httptest.NewRecorder()
		v.ServeHTTP(w, request("GET", id, bearer, "", nil))
		if w.Code != 200 || w.Header().Get("ETag") != etag(uint64(revision+1)) || w.Body.Len() != 10000 ||
			!bytes.Equal(w.Body.Bytes(), bytes.Repeat([]byte{w.Body.Bytes()[0]}, 10000)) {
			t.Fatal("inconsistent read")
		}
	}
}

func TestCreateQuota(t *testing.T) {
	v := temporary(t, "", 1024)
	for i := 0; i < 4; i++ {
		r := request("PUT", sample(byte(i)), bearer, "*", blob)
		r.Header.Set("X-Real-IP", fmt.Sprintf("2001:db8::%d", i))
		check(t, v, r, 201, etag(1), nil)
	}
	r := request("PUT", sample(8), bearer, "*", blob)
	r.Header.Set("X-Real-IP", "2001:db8::42")
	check(t, v, r, 429, "", nil)
	r = request("PUT", sample(0), bearer, etag(1), blob)
	r.Header.Set("X-Real-IP", "2001:db8::42")
	check(t, v, r, 200, etag(2), nil)
	for i := 4; i < 64; i++ {
		r := request("PUT", sample(byte(i)), bearer, "*", blob)
		r.Header.Set("X-Real-IP", fmt.Sprintf("192.0.2.%d", i))
		check(t, v, r, 201, etag(1), nil)
	}
	check(t, v, request("PUT", sample(90), bearer, "*", blob), 429, "", nil)
	if !v.mayCreate("192.0.2.6", time.Now().Add(time.Hour)) || len(v.created) != 0 {
		t.Fatal("quota expiry")
	}
}

func TestCorruptState(t *testing.T) {
	v := temporary(t, "", 1)
	check(t, v, request("PUT", id, bearer, "*", blob), 201, etag(1), nil)
	if err := os.Truncate(filepath.Join(v.dir.Name(), id), headerSize+1); err != nil {
		t.Fatal(err)
	}
	check(t, v, request("GET", id, bearer, "", nil), 503, "", nil)
	check(t, v, request("PUT", id, bearer, etag(1), blob), 503, "", nil)
	check(t, v, request("DELETE", id, bearer, etag(1), nil), 503, "", nil)
}

func TestTransport(t *testing.T) {
	v := temporary(t, "", 2)
	server := httptest.NewServer(v)
	defer server.Close()
	for _, method := range []string{"PUT", "GET", "DELETE"} {
		var reader io.Reader
		if method == "PUT" {
			reader = bytes.NewReader(blob)
		}
		r, err := http.NewRequest(method, server.URL+prefix+id, reader)
		if err != nil {
			t.Fatal(err)
		}
		r.Header.Set("Authorization", "Bearer "+bearer)
		if method == "PUT" {
			r.Header.Set("If-None-Match", "*")
			r.Header.Set("X-VeyShell-Create", setupCode)
		}
		if method == "DELETE" {
			r.Header.Set("If-Match", etag(1))
		}
		resp, err := server.Client().Do(r)
		if err != nil {
			t.Fatal(err)
		}
		b, err := io.ReadAll(resp.Body)
		resp.Body.Close()
		if err != nil || resp.StatusCode != map[string]int{"PUT": 201, "GET": 200, "DELETE": 204}[method] {
			t.Fatalf("%v %d", err, resp.StatusCode)
		}
		if method == "GET" && (!bytes.Equal(b, blob) || resp.Header.Get("ETag") != etag(1)) {
			t.Fatal("transport mismatch")
		}
	}
}
