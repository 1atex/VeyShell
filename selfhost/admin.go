package main

import (
	"archive/tar"
	"bytes"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"syscall"
)

// Run from a private working directory. Only vault records are backed up.
const (
	dataDir   = "vaults"
	tokenFile = "create.token"
)

var errUnsafe = errors.New("unsafe state or invalid input")

func manage(args []string) error {
	if len(args) != 1 {
		return errUnsafe
	}
	switch args[0] {
	case "show":
		token, err := readToken(tokenFile)
		if err != nil {
			return err
		}
		_, err = fmt.Printf("%s#%s\n", os.Getenv("SYNC_HOST"), token)
		return err
	case "init", "rotate":
		if err := os.MkdirAll(dataDir, 0700); err != nil {
			return err
		}
		return createToken(tokenFile, args[0] == "rotate")
	case "backup", "restore":
		v, err := openVault(dataDir, capacity)
		if err != nil {
			return err
		}
		defer v.dir.Close()
		if args[0] == "backup" {
			return backup(dataDir, os.Stdout)
		}
		if v.size != 0 {
			return errUnsafe
		}
		return restore(dataDir, os.Stdin)
	}
	return errUnsafe
}

func readToken(path string) (string, error) {
	f, err := os.OpenFile(path, os.O_RDONLY|syscall.O_NOFOLLOW|syscall.O_NONBLOCK, 0)
	if err != nil {
		return "", err
	}
	defer f.Close()
	st, err := f.Stat()
	if err != nil || !st.Mode().IsRegular() || st.Mode().Perm()&0077 != 0 || st.Size() != 43 {
		return "", errUnsafe
	}
	var raw [43]byte
	if _, err = io.ReadFull(f, raw[:]); err != nil {
		return "", err
	}
	if _, ok := decode(string(raw[:])); !ok {
		return "", errUnsafe
	}
	return string(raw[:]), nil
}

func createToken(path string, rotate bool) error {
	_, err := readToken(path)
	if err == nil && !rotate {
		return nil
	}
	if err != nil && (!errors.Is(err, os.ErrNotExist) || rotate) {
		return err
	}
	var secret [32]byte
	if _, err = rand.Read(secret[:]); err != nil {
		return err
	}
	f, err := os.CreateTemp(filepath.Dir(path), ".new-token-")
	if err != nil {
		return err
	}
	defer os.Remove(f.Name())
	if _, err = f.WriteString(base64.RawURLEncoding.EncodeToString(secret[:])); err == nil {
		err = f.Sync()
	}
	closeErr := f.Close()
	if err != nil {
		return err
	}
	if closeErr != nil {
		return closeErr
	}
	if rotate {
		return os.Rename(f.Name(), path)
	}
	return os.Link(f.Name(), path)
}

// The final digest detects truncated transfers and accidental corruption.
// Restore only archives from trusted storage. This is not a signature.
const manifest = "manifest"

func validRecord(raw []byte) bool {
	if len(raw) < headerSize+minBytes || len(raw) > headerSize+maxBytes ||
		binary.BigEndian.Uint64(raw[4:12]) == 0 ||
		int(binary.BigEndian.Uint32(raw[12:16])) != len(raw)-headerSize {
		return false
	}
	switch string(raw[:4]) {
	case magic:
		return true
	case deviceMagic:
		r := parseRoster(raw[headerSize:], len(raw)-headerSize)
		return r != nil && bytes.Equal(r.hash(0), raw[16:headerSize])
	default:
		return false
	}
}

func backup(dir string, w io.Writer) error {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return err
	}
	tw := tar.NewWriter(w)
	write := func(name string, data []byte) error {
		if err := tw.WriteHeader(&tar.Header{Name: name, Mode: 0600, Size: int64(len(data)), Format: tar.FormatUSTAR}); err != nil {
			return err
		}
		_, err := tw.Write(data)
		return err
	}
	hash := sha256.New()
	hash.Write([]byte(os.Getenv("SYNC_HOST")))
	for _, entry := range entries {
		name := entry.Name()
		info, err := entry.Info()
		if _, ok := decode(name); !ok || err != nil || !info.Mode().IsRegular() || info.Mode().Perm()&0077 != 0 || info.Size() > headerSize+maxBytes {
			return errUnsafe
		}
		raw, err := os.ReadFile(filepath.Join(dir, name))
		if err != nil || !validRecord(raw) {
			return errUnsafe
		}
		hash.Write([]byte(name))
		hash.Write(raw)
		if err := write(name, raw); err != nil {
			return err
		}
	}
	if err := write(manifest, hash.Sum(nil)); err != nil {
		return err
	}
	return tw.Close()
}

func restore(dir string, r io.Reader) error {
	// Stage records outside the live directory. rename(2) refuses to replace
	// a nonempty directory even if another writer races this command.
	temp, err := os.MkdirTemp(filepath.Dir(dir), ".restore-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(temp)
	tr := tar.NewReader(r)
	hash := sha256.New()
	hash.Write([]byte(os.Getenv("SYNC_HOST")))
	for n := 0; n <= capacity; n++ {
		h, err := tr.Next()
		if err != nil || h.Typeflag != tar.TypeReg || h.Format != tar.FormatUSTAR || h.Size > headerSize+maxBytes {
			return errUnsafe
		}
		raw, err := io.ReadAll(tr)
		if err != nil {
			return err
		}
		if h.Name == manifest {
			if !bytes.Equal(raw, hash.Sum(nil)) {
				return errUnsafe
			}
			if _, err := tr.Next(); err != io.EOF {
				return errUnsafe
			}
			return syscall.Rename(temp, dir)
		}
		if _, ok := decode(h.Name); !ok || !validRecord(raw) {
			return errUnsafe
		}
		f, err := os.OpenFile(filepath.Join(temp, h.Name), os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0600)
		if err != nil {
			return err
		}
		if _, err = f.Write(raw); err == nil {
			err = f.Sync()
		}
		closeErr := f.Close()
		if err != nil {
			return err
		}
		if closeErr != nil {
			return closeErr
		}
		hash.Write([]byte(h.Name))
		hash.Write(raw)
	}
	return errUnsafe
}
