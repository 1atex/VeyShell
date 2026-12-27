package main

import (
	"bytes"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/binary"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"regexp"
	"strconv"
	"strings"
	"unicode"
	"unicode/utf16"
	"unicode/utf8"
)

// Keep this whitelist aligned with portable/lib/models.dart. Credentials,
// fingerprints and credential bindings are always local to a device.
type profile struct {
	ID    string `json:"id"`
	Name  string `json:"name"`
	Host  string `json:"host"`
	User  string `json:"user"`
	Port  int    `json:"port"`
	Group string `json:"group"`
}

type book struct {
	Schema int       `json:"schema"`
	Hosts  []profile `json:"hosts"`
}

var badBook = errors.New("invalid or incompatible profiles (check usernames, names, duplicates and maximum size)")
var b64 = base64.RawURLEncoding.Strict()
var address = regexp.MustCompile(`^[A-Za-z0-9.::_-]{1,253}$`)
var identifier = regexp.MustCompile(`^[A-Za-z0-9_-]{1,64}$`)

func validText(s string, n int) bool {
	return utf8.ValidString(s) && len(utf16.Encode([]rune(s))) <= n && !strings.ContainsFunc(s, func(r rune) bool {
		return unicode.IsControl(r) || (r >= 0x202a && r <= 0x202e) || (r >= 0x2066 && r <= 0x2069)
	})
}
func (b book) validate() error {
	if b.Schema != 1 || b.Hosts == nil || len(b.Hosts) > 4096 {
		return badBook
	}
	ids, names := map[string]bool{}, map[string]bool{}
	for _, p := range b.Hosts {
		name := strings.ToLower(p.Group + "\t" + p.Name)
		if !identifier.MatchString(p.ID) || ids[p.ID] || names[name] || !validText(p.Name, 80) ||
			strings.TrimSpace(p.Name) == "" || !validText(p.Group, 256) || !validText(p.User, 128) ||
			p.User == "" || strings.ContainsFunc(p.User, unicode.IsSpace) || !address.MatchString(p.Host) || p.Port < 1 || p.Port > 65535 {
			return badBook
		}
		ids[p.ID], names[name] = true, true
	}
	return nil
}

func parseCloud(data []byte) (book, error) {
	var b book
	d := json.NewDecoder(bytes.NewReader(data))
	d.DisallowUnknownFields()
	if !utf8.Valid(data) || d.Decode(&b) != nil || d.Decode(new(any)) != io.EOF || b.validate() != nil {
		return book{}, badBook
	}
	return b, nil
}

// Preserve a cloud ID only for the same SSH endpoint. Reusing an ID solely
// because a display name matches could rebind another device's local key.
func windowsBook(data []byte, previous book) (book, error) {
	if len(data) == 0 || len(data) > 4<<20 || !utf8.Valid(data) {
		return book{}, badBook
	}
	b := book{Schema: 1}
	type endpoint struct {
		host, user string
		port       int
	}
	key := func(p profile) endpoint { return endpoint{p.Host, p.User, p.Port} }
	previousIDs := map[endpoint][]string{}
	localCount := map[endpoint]int{}
	exact := map[profile]string{}
	for _, p := range previous.Hosts {
		k := key(p)
		previousIDs[k] = append(previousIDs[k], p.ID)
		id := p.ID
		p.ID = ""
		exact[p] = id
	}
	for _, line := range strings.Split(strings.TrimSuffix(string(data), "\n"), "\n") {
		fields := strings.Split(strings.TrimSuffix(line, "\r"), "\t")
		if len(fields) != 5 && len(fields) != 7 || len(b.Hosts) >= 4096 {
			return book{}, badBook
		}
		port, err := strconv.Atoi(fields[3])
		if err != nil {
			return book{}, badBook
		}
		p := profile{Name: fields[0], Group: fields[1], Host: fields[2], Port: port, User: fields[4]}
		localCount[key(p)]++
		b.Hosts = append(b.Hosts, p)
	}
	// A rename or group move is unambiguous only for a one-to-one
	// endpoint match. Aliases require exact matches regardless of row order.
	for i := range b.Hosts {
		p := &b.Hosts[i]
		k := key(*p)
		if ids := previousIDs[k]; len(ids) == 1 && localCount[k] == 1 {
			p.ID = ids[0]
		} else {
			p.ID = exact[*p]
		}
		if p.ID == "" {
			var r [16]byte
			rand.Read(r[:])
			p.ID = b64.EncodeToString(r[:])
		}
	}
	return b, b.validate()
}

// Windows 2.5.4 app/src/backup.rs. An ordinary local archive with one file,
// not the encrypted wire format. Never include old user preferences or SSH keys.
func archive(b book) ([]byte, error) {
	if len(b.Hosts) == 0 || b.validate() != nil {
		return nil, badBook
	}
	var rows bytes.Buffer
	for _, p := range b.Hosts {
		fmt.Fprintf(&rows, "%s\t%s\t%s\t%d\t%s\n", p.Name, p.Group, p.Host, p.Port, p.User)
	}
	name := "profiles.tsv"
	raw := append([]byte("VEYRAB01"), byte(len(name)))
	raw = append(raw, name...)
	raw = binary.LittleEndian.AppendUint32(raw, uint32(rows.Len()))
	raw = append(raw, rows.Bytes()...)
	sum := sha256.Sum256(raw)
	return append(raw, sum[:]...), nil
}

func exportBook(path string, b book) error {
	buf, err := archive(b)
	if err != nil {
		return err
	}
	f, err := os.OpenFile(path, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600)
	if err != nil {
		return errors.New("cannot create a new archive, choose a private location and an unused name")
	}
	if _, err = f.Write(buf); err == nil {
		err = f.Sync()
	}
	if closeErr := f.Close(); err == nil {
		err = closeErr
	}
	if err != nil {
		return errors.New("archive write failed, discard partial output")
	}
	return nil
}
