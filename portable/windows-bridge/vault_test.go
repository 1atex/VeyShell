package main

import (
	"bytes"
	"crypto/sha256"
	"encoding/binary"
	"encoding/json"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// Synthetic fixture only. master = 00..1f, nonce = 00..17, revision = 1.
// Independently calculated using cryptography HKDF and libsodium.
const fixture = `{"schema":1,"hosts":[{"id":"AAECAwQFBgcICQoLDA0ODw","name":"Demo","host":"server.example","user":"demo","port":22,"group":"Lab"}]}`
const encrypted = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYX6RHxty6GP6RSr6UZQuyiaBV9vQwowTUwf_ZdlQ8WLIO1c_Z_hWKtB5eO2I3U5mI3xJafVRbavSqWED6f2RlIZuoV4BbIEpFfKcazjIj8gOXLtCXLYgYfNARRst3J6oHahFPZEoggdMiE222ngpf9lJIp7ah5EoDdv71179a9MpjYf6vq3xRyYJy8A-QzraQwO_0"

func sample(t *testing.T) (keys, book) {
	t.Helper()
	var raw [32]byte
	for i := range raw {
		raw[i] = byte(i)
	}
	k, err := derive("vs1." + b64.EncodeToString(raw[:]))
	if err != nil || k.id != "zJYu_PKdimuNnX0DccPRHJC4zlieMpf_RFXlrkQXt8I" || k.auth != "7FEh8F2TKi_x2f708KLKPfwMQ9eew_eZ6705OG0RKCg" {
		t.Fatal("key derivation mismatch")
	}
	b, err := parseCloud([]byte(fixture))
	if err != nil {
		t.Fatal(err)
	}
	return k, b
}

func TestVector(t *testing.T) {
	k, b := sample(t)
	data, err := b64.DecodeString(encrypted)
	if err != nil {
		t.Fatal(err)
	}
	out, err := k.open(data, 1)
	if err != nil || out.Hosts[0] != b.Hosts[0] {
		t.Fatal("fixture mismatch")
	}
	raw, _ := json.Marshal(out)
	if string(raw) != fixture {
		t.Fatal("schema mismatch")
	}
	if _, err = k.open(data, 2); err == nil {
		t.Fatal("revision substitution")
	}
	data[28] ^= 1
	if _, err = k.open(data, 1); err == nil {
		t.Fatal("tampered ciphertext")
	}
	a, _ := k.seal(b, 2)
	second, _ := k.seal(b, 2)
	if len(a) < 40 || bytes.Equal(a, second) || bytes.Contains(a, []byte("server.example")) {
		t.Fatal("seal failed")
	}
	if _, err = k.open(a, 2); err != nil {
		t.Fatal("round-trip failed")
	}
}

func TestProfiles(t *testing.T) {
	_, old := sample(t)
	line := "Demo\tLab\tserver.example\t22\tdemo"
	b, err := windowsBook([]byte(line+"\tUS\tterminal\r\n"), old)
	if err != nil || b.Hosts[0] != old.Hosts[0] {
		t.Fatal("profile mismatch")
	}
	for _, changed := range []string{"Demo\tLab\tserver.example\t22\tother", "Demo\tLab\tserver.example\t2200\tdemo", "Demo\tLab\tdifferent.example\t22\tdemo"} {
		b2, err := windowsBook([]byte(changed), old)
		if err != nil || b2.Hosts[0].ID == old.Hosts[0].ID {
			t.Fatal("profile ID reused after endpoint change")
		}
	}
	for _, bad := range []string{"", line + "\told-password", line + "\n" + line, "Demo\tLab\tserver.example\t22\t", line + "\rtest"} {
		if _, err := windowsBook([]byte(bad), old); err == nil {
			t.Fatal("accepted invalid book")
		}
	}
	if _, err := parseCloud([]byte(strings.Replace(fixture, `"group"`, `"password":"dummy","group"`, 1))); err == nil {
		t.Fatal("accepted unknown field")
	}
	data, err := archive(b)
	if err != nil {
		t.Fatal(err)
	}
	end := len(data) - 32
	sum := sha256.Sum256(data[:end])
	if !bytes.Equal(data[end:], sum[:]) || string(data[:21]) != "VEYRAB01\x0cprofiles.tsv" || int(binary.LittleEndian.Uint32(data[21:25])) != len(line)+1 || string(data[25:end]) != line+"\n" {
		t.Fatal("archive format")
	}
	dir := t.TempDir()
	path := filepath.Join(dir, "book.veyra")
	if err := exportBook(path, b); err != nil {
		t.Fatal(err)
	}
	if err := exportBook(path, b); err == nil {
		t.Fatal("overwritten local file")
	}
	written, _ := os.ReadFile(path)
	if !bytes.Equal(written, data) {
		t.Fatal("bad export")
	}
}

func TestWindowsProfileIdentity(t *testing.T) {
	first := profile{ID: "one", Name: "Demo", Group: "Lab", Host: "server.example", Port: 22, User: "demo"}
	second := first
	second.ID, second.Name = "two", "Alias"
	const suffix = "\tserver.example\t22\tdemo"
	const original = "Demo\tLab" + suffix
	const alias = "Alias\tLab" + suffix
	const renamed = "Other\tLab" + suffix
	for _, tc := range []struct {
		name string
		old  []profile
		rows []string
		want []string // Empty denotes a fresh ID.
	}{
		{"rename", []profile{first}, []string{renamed}, []string{"one"}},
		{"move", []profile{first}, []string{"Demo\tNew" + suffix}, []string{"one"}},
		{"rename and move", []profile{first}, []string{"Other\tNew" + suffix}, []string{"one"}},
		{"changed user", []profile{first}, []string{renamed + "2"}, []string{""}},
		{"two aliases reordered", []profile{first, second}, []string{alias, original}, []string{"two", "one"}},
		{"one new alias first", []profile{first}, []string{alias, original}, []string{"", "one"}},
		{"two aliases renamed", []profile{first, second}, []string{renamed, "Third\tLab" + suffix}, []string{"", ""}},
		{"one alias renamed", []profile{first, second}, []string{original, renamed}, []string{"one", ""}},
		{"ambiguous consolidation", []profile{first, second}, []string{renamed}, []string{""}},
		{"removed other alias", []profile{first, second}, []string{alias}, []string{"two"}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			got, err := windowsBook([]byte(strings.Join(tc.rows, "\n")), book{Schema: 1, Hosts: tc.old})
			if err != nil || len(got.Hosts) != len(tc.want) {
				t.Fatalf("conversion failed: %v", err)
			}
			for i, p := range got.Hosts {
				if tc.want[i] == "" {
					id, err := b64.DecodeString(p.ID)
					if err != nil || len(id) != 16 {
						t.Fatalf("expected a fresh ID for row %d", i)
					}
				} else if p.ID != tc.want[i] {
					t.Fatalf("row %d: wanted %s, got %s", i, tc.want[i], p.ID)
				}
			}
		})
	}
}

type mock func(*http.Request) (*http.Response, error)

func TestIsolatedWindowsBook(t *testing.T) {
	dir := t.TempDir()
	t.Setenv("LOCALAPPDATA", dir)
	if _, err := localProfiles(); err == nil {
		t.Fatal("unexpected fallback outside isolated profile")
	}
	dir = filepath.Join(dir, "Veyra")
	if err := os.Mkdir(dir, 0700); err != nil {
		t.Fatal(err)
	}
	tsv := []byte("Демо\tLab\tserver.example\t22\tdemo\n")
	if err := os.WriteFile(filepath.Join(dir, "profiles.tsv"), tsv, 0600); err != nil {
		t.Fatal(err)
	}
	data, err := localProfiles()
	if err != nil || !bytes.Equal(data, tsv) {
		t.Fatal("local book read failed")
	}
	b, err := windowsBook(data, book{})
	if err != nil || b.Hosts[0].Name != "Демо" {
		t.Fatal("UTF-8 import")
	}
}

func (m mock) RoundTrip(r *http.Request) (*http.Response, error) { return m(r) }
func TestTransport(t *testing.T) {
	k, b := sample(t)
	client := makeClient()
	var stored []byte
	var current uint64
	client.Transport = mock(func(r *http.Request) (*http.Response, error) {
		if r.URL.String() != service+k.id || r.Header.Get("Authorization") != "Bearer "+k.auth {
			t.Fatal("wrong endpoint or token")
		}
		resp := &http.Response{StatusCode: 200, Header: make(http.Header), Body: http.NoBody}
		switch r.Method {
		case "PUT":
			if current == 0 {
				if r.Header.Get("If-None-Match") != "*" {
					t.Fatal("missing create condition")
				}
				resp.StatusCode = 201
			} else if r.Header.Get("If-Match") != tag(current) {
				resp.StatusCode = 412
				return resp, nil
			}
			current++
			stored, _ = io.ReadAll(r.Body)
		case "GET":
			resp.Body = io.NopCloser(bytes.NewReader(stored))
		default:
			t.Fatal("unexpected method")
		}
		resp.Header.Set("ETag", tag(current))
		return resp, nil
	})
	for v := uint64(0); v < 2; v++ {
		if _, got, err := k.exchange(client, &b, v); err != nil || got != v+1 {
			t.Fatal("write failed")
		}
		out, got, err := k.exchange(client, nil, 0)
		if err != nil || got != v+1 || out.Hosts[0] != b.Hosts[0] {
			t.Fatal("read failed")
		}
	}
	if _, _, err := k.exchange(client, &b, 1); err != conflict {
		t.Fatal("stale revision accepted")
	}
	client.Transport = mock(func(r *http.Request) (*http.Response, error) {
		if r.URL.Host != "veyshell.tech" {
			t.Fatal("followed redirect")
		}
		return &http.Response{StatusCode: 307, Header: http.Header{"Location": {"https://example.test/"}}, Body: http.NoBody}, nil
	})
	if _, _, err := k.exchange(client, nil, 0); err == nil {
		t.Fatal("redirect accepted")
	}
}
