package main

import (
	"bytes"
	"crypto/subtle"
	"io"
)

const (
	devicePrefix = "/sync/v2/vault/"
	deviceMagic  = "VSV2" // local record, same length and offsets as VSV1
	rosterMagic  = "VSD2" // wire format
	maxDevices   = 16
	slotSize     = 16 + 32 + 72 + 104
	rosterHeader = 5
)

// Each slot contains a tag, a hash of a random bearer, a wrapped content key
// and an encrypted label. The server never unwraps the keys. The first slot
// is reserved for the owner. Its hash is also stored in the local header.
type roster []byte

func (r roster) tag(i int) []byte {
	start := rosterHeader + i*slotSize
	return r[start : start+16]
}

func (r roster) hash(i int) []byte {
	start := rosterHeader + i*slotSize + 16
	return r[start : start+32]
}

func (r roster) contains(hash []byte) bool {
	match := 0
	for i := 0; i < int(r[4]); i++ {
		match |= subtle.ConstantTimeCompare(r.hash(i), hash)
	}
	return match == 1
}

// b can be the whole incoming body or just the bounded head of a disk
// record. Never read a full book to authenticate a device.
func parseRoster(b []byte, bodySize int) roster {
	if len(b) < rosterHeader || string(b[:4]) != rosterMagic || b[4] == 0 || b[4] > maxDevices {
		return nil
	}
	end := rosterHeader + int(b[4])*slotSize
	if len(b) < end || bodySize < end+minBytes || bodySize > maxBytes {
		return nil
	}
	r := roster(b[:end])
	var zero [32]byte
	for i := 0; i < int(r[4]); i++ {
		if bytes.Equal(r.tag(i), zero[:16]) != (i == 0) || bytes.Equal(r.hash(i), zero[:]) {
			return nil
		}
		for j := 0; j < i; j++ {
			if bytes.Equal(r.tag(i), r.tag(j)) || bytes.Equal(r.hash(i), r.hash(j)) {
				return nil
			}
		}
	}
	return r
}

func storedRoster(f io.ReaderAt, bodySize int, owner []byte) roster {
	var head [rosterHeader + maxDevices*slotSize]byte
	n := len(head)
	if bodySize < n {
		n = bodySize
	}
	if _, err := f.ReadAt(head[:n], headerSize); err != nil {
		return nil
	}
	r := parseRoster(head[:n], bodySize)
	if r == nil || !bytes.Equal(r.hash(0), owner) {
		return nil
	}
	return r
}
