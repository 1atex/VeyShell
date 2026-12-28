// VeyShell sync stores opaque client-encrypted blobs. It has no decryption key.
package main

import (
	"context"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/base64"
	"io"
	"log"
	"net"
	"net/http"
	"os"
	"os/signal"
	"strconv"
	"strings"
	"syscall"
	"time"
)

const (
	capacity  = 1024
	prefix    = "/sync/v1/vault/"
	minBytes  = 40
	maxBytes  = 1 << 20
	maxActive = 8
)

func main() {
	syscall.Umask(0077)
	if run(os.Args[1:]) != nil {
		// Avoid printing paths, URLs, credentials or other request details.
		log.Fatal("vault service failed")
	}
}

func run(args []string) error {
	if len(args) > 0 {
		return manage(args)
	}
	bind := os.Getenv("VAULT_LISTEN")
	if bind == "" {
		bind = "127.0.0.1:18467"
	}
	token, err := readToken(tokenFile)
	if err != nil {
		return err
	}
	store, err := openVault(dataDir, capacity)
	if err != nil {
		return err
	}
	defer store.dir.Close()
	store.createHash = sha256.Sum256([]byte(token))
	srv := &http.Server{
		Addr: bind, Handler: store,
		ReadHeaderTimeout: 5 * time.Second, ReadTimeout: 30 * time.Second,
		WriteTimeout: 40 * time.Second, IdleTimeout: 20 * time.Second,
		MaxHeaderBytes: 8192, ErrorLog: log.New(io.Discard, "", 0),
	}
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	ln, err := net.Listen("tcp4", bind)
	if err != nil {
		return err
	}
	done := make(chan error, 1)
	go func() { done <- srv.Serve(ln) }()
	select {
	case err = <-done:
		return err
	case <-ctx.Done():
		timeout, cancel := context.WithTimeout(context.Background(), 42*time.Second)
		defer cancel()
		return srv.Shutdown(timeout)
	}
}

func decode(value string) ([]byte, bool) {
	if len(value) != 43 {
		return nil, false
	}
	data, err := base64.RawURLEncoding.Strict().DecodeString(value)
	return data, err == nil && len(data) == 32
}

func authorization(h http.Header) ([32]byte, bool) {
	values := h.Values("Authorization")
	if len(values) != 1 || !strings.HasPrefix(values[0], "Bearer ") {
		return [32]byte{}, false
	}
	raw, ok := decode(values[0][len("Bearer "):])
	if !ok {
		return [32]byte{}, false
	}
	return sha256.Sum256(raw), true
}

func etag(n uint64) string { return `"` + strconv.FormatUint(n, 10) + `"` }

// Only an explicit create or an exact revision is allowed. No wildcard updates.
func condition(r *http.Request) (uint64, bool) {
	match, none := r.Header.Values("If-Match"), r.Header.Values("If-None-Match")
	if r.Method == "PUT" && len(match) == 0 && len(none) == 1 && none[0] == "*" {
		return 0, true
	}
	if len(match) != 1 || len(none) != 0 || len(match[0]) < 3 {
		return 0, false
	}
	s := match[0]
	n, err := strconv.ParseUint(s[1:len(s)-1], 10, 64)
	return n, err == nil && n > 0 && etag(n) == s
}

func (v *vault) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Cache-Control", "private, no-store")
	w.Header().Set("X-Content-Type-Options", "nosniff")
	w.Header().Set("Content-Type", "application/octet-stream")
	if r.RequestURI == "/healthz" && r.Method == "GET" {
		w.WriteHeader(204)
		return
	}
	if !v.allow(time.Now()) {
		w.Header().Set("Retry-After", "1")
		w.WriteHeader(429)
		return
	}
	device := strings.HasPrefix(r.URL.Path, devicePrefix)
	pathPrefix := prefix
	if device {
		pathPrefix = devicePrefix
	}
	id := strings.TrimPrefix(r.URL.Path, pathPrefix)
	if _, ok := decode(id); !ok || r.RequestURI != pathPrefix+id {
		w.WriteHeader(404)
		return
	}
	if r.Method != "GET" && r.Method != "PUT" && r.Method != "DELETE" {
		w.Header().Set("Allow", "GET, PUT, DELETE")
		w.WriteHeader(405)
		return
	}
	hash, ok := authorization(r.Header)
	if !ok {
		w.Header().Set("WWW-Authenticate", "Bearer")
		w.WriteHeader(401)
		return
	}
	if len(r.Header.Values("Content-Encoding")) != 0 || len(r.Header.Values("Content-Range")) != 0 ||
		(r.Method != "PUT" && r.ContentLength != 0) {
		w.WriteHeader(400)
		return
	}
	var expected uint64
	if r.Method != "GET" {
		expected, ok = condition(r)
		if !ok || (device && expected == 0) {
			w.WriteHeader(428)
			return
		}
	}
	// Provisioning never substitutes for the per-vault bearer credential.
	create := r.Header.Values("X-VeyShell-Create")
	if r.Method == "PUT" && expected == 0 {
		if len(create) != 1 || len(create[0]) != 43 {
			w.WriteHeader(403)
			return
		}
		hash := sha256.Sum256([]byte(create[0]))
		if subtle.ConstantTimeCompare(hash[:], v.createHash[:]) != 1 {
			w.WriteHeader(403)
			return
		}
	} else if len(create) != 0 {
		w.WriteHeader(400)
		return
	}
	select {
	case v.active <- struct{}{}:
		defer func() { <-v.active }()
	default:
		w.Header().Set("Retry-After", "5")
		w.WriteHeader(503)
		return
	}
	var blob []byte
	if r.Method == "PUT" {
		if r.ContentLength > maxBytes {
			w.WriteHeader(413)
			return
		}
		var err error
		blob, err = io.ReadAll(http.MaxBytesReader(w, r.Body, maxBytes+1))
		if len(blob) > maxBytes {
			w.WriteHeader(413)
			return
		}
		if err != nil || len(blob) < minBytes {
			w.WriteHeader(400)
			return
		}
	}
	code, version, data := v.apply(r.Method, id, hash, expected, blob, clientIP(r), device)
	if code == 429 {
		w.Header().Set("Retry-After", "3600")
	}
	if version != 0 {
		w.Header().Set("ETag", etag(version))
	}
	if data != nil {
		w.Header().Set("Content-Length", strconv.Itoa(len(data)))
	}
	w.WriteHeader(code)
	if data != nil {
		_, _ = w.Write(data)
	}
}

// Caddy overwrites X-Real-IP. Group IPv6 addresses by /64.
func clientIP(r *http.Request) string {
	ip := net.ParseIP(r.Header.Get("X-Real-IP"))
	if ip == nil {
		addr, _, _ := net.SplitHostPort(r.RemoteAddr)
		ip = net.ParseIP(addr)
	}
	if ipv4 := ip.To4(); ipv4 != nil {
		return ipv4.String()
	}
	return ip.Mask(net.CIDRMask(64, 128)).String()
}
