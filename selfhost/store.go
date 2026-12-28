package main

import (
	"bytes"
	"crypto/subtle"
	"encoding/binary"
	"errors"
	"io"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"syscall"
	"time"
)

// Each file contains a fixed header followed by the unmodified ciphertext.
// The header is local metadata, never included in the response.
const (
	magic      = "VSV1"
	headerSize = 4 + 8 + 4 + 32
	tempPrefix = ".pending-"
)

type vault struct {
	dir        *os.File
	active     chan struct{}
	mu         sync.Mutex
	size, cap  int
	created    map[string][]time.Time
	createHash [32]byte
	limitMu    sync.Mutex
	window     time.Time
	requests   int
}

// Bound work independently of the number of source IPs hitting a small host.
func (v *vault) allow(now time.Time) bool {
	v.limitMu.Lock()
	defer v.limitMu.Unlock()
	if now.Sub(v.window) >= time.Second {
		v.window, v.requests = now, 0
	}
	if v.requests >= 128 {
		return false
	}
	v.requests++
	return true
}

func openVault(path string, capacity int) (*vault, error) {
	dir, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	v := &vault{dir: dir, cap: capacity, active: make(chan struct{}, maxActive), created: make(map[string][]time.Time)}
	if err := v.initialize(); err != nil {
		dir.Close()
		return nil, err
	}
	return v, nil
}

func (v *vault) initialize() error {
	st, err := v.dir.Stat()
	if err != nil || !st.IsDir() || st.Mode().Perm()&0077 != 0 {
		return errors.New("insecure state directory")
	}
	if err := syscall.Flock(int(v.dir.Fd()), syscall.LOCK_EX|syscall.LOCK_NB); err != nil {
		return err
	}
	files, err := v.dir.ReadDir(-1)
	if err != nil {
		return err
	}
	for _, file := range files {
		name := file.Name()
		if !file.Type().IsRegular() {
			return errors.New("unexpected state file type")
		}
		if strings.HasPrefix(name, tempPrefix) {
			if err := os.Remove(filepath.Join(v.dir.Name(), name)); err != nil {
				return err
			}
			continue
		}
		if _, ok := decode(name); !ok {
			return errors.New("unexpected state file")
		}
		v.size++
	}
	return nil
}

// Do not retain client addresses on disk. Only successful creations use
// quota. This map can contain at most 64 recent events across all addresses.
func (v *vault) mayCreate(ip string, now time.Time) bool {
	total := 0
	for addr, events := range v.created {
		for len(events) > 0 && now.Sub(events[0]) >= time.Hour {
			events = events[1:]
		}
		if len(events) == 0 {
			delete(v.created, addr)
		} else {
			v.created[addr] = events
			total += len(events)
		}
	}
	return total < 64 && len(v.created[ip]) < 4
}

// All checks and file replacements are serialized under one process lock.
// Neither reading request bodies nor transmitting responses holds this lock.
func (v *vault) apply(method, id string, hash [32]byte, expected uint64, body []byte, ip string, device bool) (int, uint64, []byte) {
	v.mu.Lock()
	defer v.mu.Unlock()
	path := filepath.Join(v.dir.Name(), id)
	f, err := os.OpenFile(path, os.O_RDONLY|syscall.O_NOFOLLOW, 0)
	if errors.Is(err, os.ErrNotExist) {
		if device || method != "PUT" || expected != 0 {
			return 404, 0, nil
		}
		now := time.Now()
		if !v.mayCreate(ip, now) {
			return 429, 0, nil
		}
		if v.size >= v.cap {
			return 507, 0, nil
		}
		if err := v.save(path, magic, hash[:], 1, body); err != nil {
			return 503, 0, nil
		}
		v.size++
		v.created[ip] = append(v.created[ip], now)
		if err := v.dir.Sync(); err != nil {
			return 503, 0, nil
		}
		return 201, 1, nil
	}
	if err != nil {
		return 503, 0, nil
	}
	defer f.Close()
	var header [headerSize]byte
	st, err := f.Stat()
	if err != nil || !st.Mode().IsRegular() || st.Mode().Perm()&0077 != 0 ||
		st.Size() < headerSize+minBytes || st.Size() > headerSize+maxBytes {
		return 503, 0, nil
	}
	if _, err := io.ReadFull(f, header[:]); err != nil ||
		int64(binary.BigEndian.Uint32(header[12:16])) != st.Size()-headerSize {
		return 503, 0, nil
	}
	version := binary.BigEndian.Uint64(header[4:12])
	if version == 0 {
		return 503, 0, nil
	}
	format := string(header[:4])
	owner := header[16:]
	isOwner := subtle.ConstantTimeCompare(owner, hash[:]) == 1
	var current roster
	switch format {
	case magic:
		// The only route from a legacy record is an authenticated v2 PUT
		// matching the exact revision. An upgrade never creates a new file.
		if !isOwner || (device && method != "PUT") {
			return 404, 0, nil
		}
	case deviceMagic:
		if !device {
			return 404, 0, nil
		}
		current = storedRoster(f, int(st.Size()-headerSize), owner)
		if current == nil {
			return 503, 0, nil
		}
		if !current.contains(hash[:]) {
			return 404, 0, nil
		}
	default:
		return 503, 0, nil
	}
	if method == "GET" {
		b := make([]byte, st.Size()-headerSize)
		if _, err := io.ReadFull(f, b); err != nil {
			return 503, 0, nil
		}
		return 200, version, b
	}
	if expected != version {
		return 412, 0, nil
	}
	if method == "DELETE" {
		if !isOwner {
			return 403, 0, nil
		}
		if err := os.Remove(path); err != nil {
			return 503, 0, nil
		}
		v.size--
		if err := v.dir.Sync(); err != nil {
			return 503, 0, nil
		}
		return 204, 0, nil
	}
	if device {
		next := parseRoster(body, len(body))
		if next == nil {
			return 400, 0, nil
		}
		if format == magic {
			// Invalidate the entire shared credential on upgrade.
			if next.contains(owner) {
				return 403, 0, nil
			}
			format, owner = deviceMagic, next.hash(0)
		} else if !bytes.Equal(next.hash(0), owner) || (!isOwner && !bytes.Equal(current, next)) {
			return 403, 0, nil
		}
	}
	if version == ^uint64(0) || v.save(path, format, owner, version+1, body) != nil || v.dir.Sync() != nil {
		return 503, 0, nil
	}
	return 200, version + 1, nil
}

func (v *vault) save(path, format string, owner []byte, version uint64, body []byte) error {
	var stat syscall.Statfs_t
	if err := syscall.Fstatfs(int(v.dir.Fd()), &stat); err != nil || stat.Bavail*uint64(stat.Bsize) < 257<<20 {
		return errors.New("insufficient free space")
	}
	var header [headerSize]byte
	copy(header[:4], format)
	binary.BigEndian.PutUint64(header[4:12], version)
	binary.BigEndian.PutUint32(header[12:16], uint32(len(body)))
	copy(header[16:], owner)
	f, err := os.CreateTemp(v.dir.Name(), tempPrefix)
	if err != nil {
		return err
	}
	defer os.Remove(f.Name())
	if _, err = f.Write(header[:]); err == nil {
		_, err = f.Write(body)
	}
	if err == nil {
		err = f.Sync()
	}
	if closeErr := f.Close(); err == nil {
		err = closeErr
	}
	if err != nil {
		return err
	}
	return os.Rename(f.Name(), path)
}
