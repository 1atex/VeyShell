package main

import (
	"bytes"
	"crypto/hkdf"
	"crypto/rand"
	"crypto/sha256"
	"crypto/tls"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"strconv"
	"time"

	"golang.org/x/crypto/chacha20poly1305"
)

const domain = "VeyShell sync v1"
const service = "https://veyshell.tech/sync/v1/vault/"
const maxBlob = 1 << 20
const maxRevision = 1<<63 - 1

var badKey = errors.New("invalid recovery code")
var integrity = errors.New("vault authentication failed, no changes made")
var conflict = errors.New("remote revision changed, pull and review it first")
var failed = errors.New("sync failed, check the network and verify the remote version before retrying")

type keys struct {
	id, auth string
	content  []byte
}

func derive(code string) (keys, error) {
	if len(code) != 47 || code[:4] != "vs1." {
		return keys{}, badKey
	}
	master, err := b64.DecodeString(code[4:])
	if err != nil || len(master) != 32 || b64.EncodeToString(master) != code[4:] {
		return keys{}, badKey
	}
	defer clear(master)
	var k keys
	for _, label := range []string{"id", "auth", "content"} {
		value, err := hkdf.Key(sha256.New, master, []byte(domain), label, 32)
		if err != nil {
			return keys{}, badKey
		}
		switch label {
		case "id":
			k.id = b64.EncodeToString(value)
		case "auth":
			k.auth = b64.EncodeToString(value)
		case "content":
			k.content = value
		}
	}
	return k, nil
}

func (k keys) aad(version uint64) []byte {
	return []byte(fmt.Sprintf("%s|%s|%d", domain, k.id, version))
}

func (k keys) seal(b book, version uint64) ([]byte, error) {
	if version < 1 || version > maxRevision || b.validate() != nil {
		return nil, badBook
	}
	plain, err := json.Marshal(b)
	if err != nil || len(plain)+40 > maxBlob {
		return nil, badBook
	}
	defer clear(plain)
	aead, err := chacha20poly1305.NewX(k.content)
	if err != nil {
		return nil, badKey
	}
	nonce := make([]byte, aead.NonceSize())
	rand.Read(nonce)
	return aead.Seal(nonce, nonce, plain, k.aad(version)), nil
}

func (k keys) open(blob []byte, version uint64) (book, error) {
	if len(blob) < 40 || len(blob) > maxBlob || version < 1 || version > maxRevision {
		return book{}, integrity
	}
	aead, err := chacha20poly1305.NewX(k.content)
	if err != nil {
		return book{}, badKey
	}
	n := aead.NonceSize()
	plain, err := aead.Open(nil, blob[:n], blob[n:], k.aad(version))
	if err != nil {
		return book{}, integrity
	}
	defer clear(plain)
	return parseCloud(plain)
}

func makeClient() *http.Client {
	return &http.Client{Timeout: 45 * time.Second,
		Transport:     &http.Transport{DisableCompression: true, TLSClientConfig: &tls.Config{MinVersion: tls.VersionTLS12}},
		CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
}

func tag(v uint64) string { return fmt.Sprintf(`"%d"`, v) }

// No automatic merge or unconditional writes. The pending ciphertext is bound
// to both the vault ID and the exact revision the server is expected to assign.
func (k keys) exchange(c *http.Client, upload *book, expected uint64) (book, uint64, error) {
	method := "GET"
	var body io.Reader
	if upload != nil {
		method = "PUT"
		blob, err := k.seal(*upload, expected+1)
		if err != nil {
			return book{}, 0, err
		}
		body = bytes.NewReader(blob)
	}
	r, err := http.NewRequest(method, service+k.id, body)
	if err != nil {
		return book{}, 0, failed
	}
	r.Header.Set("Authorization", "Bearer "+k.auth)
	r.Header.Set("Cache-Control", "no-store")
	if upload != nil {
		r.Header.Set("Content-Type", "application/octet-stream")
		if expected == 0 {
			r.Header.Set("If-None-Match", "*")
		} else {
			r.Header.Set("If-Match", tag(expected))
		}
	}
	resp, err := c.Do(r)
	if err != nil {
		return book{}, 0, failed
	}
	defer resp.Body.Close()
	switch resp.StatusCode {
	case 404:
		return book{}, 0, errors.New("vault unavailable, verify recovery code")
	case 412:
		return book{}, 0, conflict
	case 429:
		return book{}, 0, errors.New("creation limit reached, try later")
	}
	wantCode := 200
	if upload != nil && expected == 0 {
		wantCode = 201
	}
	tags := resp.Header.Values("ETag")
	if resp.StatusCode != wantCode || len(tags) != 1 || len(tags[0]) < 3 {
		return book{}, 0, failed
	}
	v, err := strconv.ParseUint(tags[0][1:len(tags[0])-1], 10, 63)
	if err != nil || v == 0 || tags[0] != tag(v) {
		return book{}, 0, failed
	}
	if upload != nil {
		if v != expected+1 {
			return book{}, 0, failed
		}
		return *upload, v, nil
	}
	blob, err := io.ReadAll(io.LimitReader(resp.Body, maxBlob+1))
	if err != nil {
		return book{}, 0, failed
	}
	b, err := k.open(blob, v)
	return b, v, err
}
