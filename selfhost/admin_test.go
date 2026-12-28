package main

import (
	"archive/tar"
	"bytes"
	"net/http/httptest"
	"os"
	"path/filepath"
	"testing"
	"time"
)

func TestProvisioning(t *testing.T) {
	v := temporary(t, "", 2)
	for _, values := range [][]string{nil, {""}, {sample(1)}, {setupCode, setupCode}, {setupCode + "="}, {bearer}} {
		r := request("PUT", id, bearer, "*", blob)
		r.Header.Del("X-VeyShell-Create")
		for _, value := range values {
			r.Header.Add("X-VeyShell-Create", value)
		}
		check(t, v, r, 403, "", nil)
	}
	check(t, v, request("PUT", id, bearer, "*", blob), 201, etag(1), nil)
	// Knowing the creation token alone grants no access to existing records.
	for _, method := range []string{"GET", "PUT", "DELETE"} {
		match := ""
		var data []byte
		if method != "GET" {
			match = etag(1)
		}
		if method == "PUT" {
			data = blob
		}
		check(t, v, request(method, id, setupCode, match, data), 404, "", nil)
		r := request(method, id, bearer, match, data)
		r.Header.Set("X-VeyShell-Create", setupCode)
		check(t, v, r, 400, "", nil)
	}
	check(t, v, request("GET", id, bearer, "", nil), 200, etag(1), blob)
}

func TestRequestLimit(t *testing.T) {
	v := temporary(t, "", 1)
	now := time.Now()
	for i := 0; i < 128; i++ {
		if !v.allow(now) {
			t.Fatal(i)
		}
	}
	if v.allow(now) {
		t.Fatal("request limit missing")
	}
	check(t, v, httptest.NewRequest("GET", "/healthz", nil), 204, "", nil)
	if !v.allow(now.Add(time.Second)) {
		t.Fatal("window not reset")
	}
}

func TestSecretFile(t *testing.T) {
	path := filepath.Join(t.TempDir(), tokenFile)
	if _, err := readToken(path); err == nil {
		t.Fatal("missing token")
	}
	if err := createToken(path, false); err != nil {
		t.Fatal(err)
	}
	original, err := readToken(path)
	if err != nil {
		t.Fatal(err)
	}
	if err := createToken(path, false); err != nil {
		t.Fatal(err)
	}
	if same, err := readToken(path); err != nil || same != original {
		t.Fatal("init rotated token")
	}
	if err := createToken(path, true); err != nil {
		t.Fatal(err)
	}
	if rotated, err := readToken(path); err != nil || rotated == original {
		t.Fatal("rotation failed")
	}
	if err := os.Symlink(path, path+"-alias"); err != nil {
		t.Fatal(err)
	}
	if _, err := readToken(path + "-alias"); err == nil {
		t.Fatal("accepted symlink")
	}
	if err := os.Chmod(path, 0644); err != nil {
		t.Fatal(err)
	}
	if _, err := readToken(path); err == nil {
		t.Fatal("accepted world-readable token")
	}
	if err := os.Chmod(path, 0600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, bytes.Repeat([]byte{'.'}, 43), 0600); err != nil {
		t.Fatal(err)
	}
	if _, err := readToken(path); err == nil {
		t.Fatal("accepted malformed token")
	}
}

func TestArchive(t *testing.T) {
	t.Setenv("SYNC_HOST", "sync.example.test")
	v := temporary(t, "", 2)
	check(t, v, request("PUT", id, bearer, "*", blob), 201, etag(1), nil)
	var archive bytes.Buffer
	if err := backup(v.dir.Name(), &archive); err != nil {
		t.Fatal(err)
	}
	dir := filepath.Join(t.TempDir(), dataDir)
	if err := os.Mkdir(dir, 0700); err != nil {
		t.Fatal(err)
	}
	reject := func(raw []byte) {
		t.Helper()
		if err := restore(dir, bytes.NewReader(raw)); err == nil {
			t.Fatal("unexpected success")
		}
		if entries, err := os.ReadDir(dir); err != nil || len(entries) != 0 {
			t.Fatal("partial restore")
		}
	}
	reject(archive.Bytes()[:1024])
	corrupt := append([]byte(nil), archive.Bytes()...)
	corrupt[512+headerSize] ^= 1
	reject(corrupt)
	var unsafe bytes.Buffer
	tw := tar.NewWriter(&unsafe)
	if err := tw.WriteHeader(&tar.Header{Name: "../outside", Mode: 0600, Size: int64(headerSize + minBytes), Format: tar.FormatUSTAR}); err != nil {
		t.Fatal(err)
	}
	if _, err := tw.Write(archive.Bytes()[512 : 512+headerSize+minBytes]); err != nil {
		t.Fatal(err)
	}
	if err := tw.Close(); err != nil {
		t.Fatal(err)
	}
	reject(unsafe.Bytes())
	t.Setenv("SYNC_HOST", "other.example.test")
	reject(archive.Bytes())
	t.Setenv("SYNC_HOST", "sync.example.test")
	if err := restore(dir, bytes.NewReader(archive.Bytes())); err != nil {
		t.Fatal(err)
	}
	if err := restore(dir, bytes.NewReader(archive.Bytes())); err == nil {
		t.Fatal("replaced existing data")
	}
	restored := temporary(t, dir, 2)
	check(t, restored, request("GET", id, bearer, "", nil), 200, etag(1), blob)
}

func TestDeviceArchive(t *testing.T) {
	t.Setenv("SYNC_HOST", "sync.example.test")
	v := temporary(t, "", 2)
	owner, member := sample(20), sample(21)
	check(t, v, request("PUT", id, bearer, "*", blob), 201, etag(1), nil)
	check(t, v, deviceRequest("PUT", bearer, etag(1), deviceBook(owner, member)), 200, etag(2), nil)
	remaining := deviceBook(owner)
	check(t, v, deviceRequest("PUT", owner, etag(2), remaining), 200, etag(3), nil)
	var archive bytes.Buffer
	if err := backup(v.dir.Name(), &archive); err != nil {
		t.Fatal(err)
	}
	dir := filepath.Join(t.TempDir(), dataDir)
	if err := os.Mkdir(dir, 0700); err != nil {
		t.Fatal(err)
	}
	if err := restore(dir, &archive); err != nil {
		t.Fatal(err)
	}
	restored := temporary(t, dir, 2)
	check(t, restored, deviceRequest("GET", owner, "", nil), 200, etag(3), remaining)
	check(t, restored, deviceRequest("GET", member, "", nil), 404, "", nil)
	check(t, restored, request("GET", id, bearer, "", nil), 404, "", nil)
	raw, err := os.ReadFile(filepath.Join(dir, id))
	if err != nil {
		t.Fatal(err)
	}
	raw[16] ^= 1
	if validRecord(raw) {
		t.Fatal("owner mismatch")
	}
}
