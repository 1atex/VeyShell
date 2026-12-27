// VeyShellSync is an explicit Windows 2.5.4 address-book transfer utility.
// No background polling. No WinCred access. No recovery key stored on disk.
package main

import (
	"crypto/rand"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"

	"golang.org/x/term"
)

func localProfiles() ([]byte, error) {
	dir := os.Getenv("LOCALAPPDATA")
	if !filepath.IsAbs(dir) {
		return nil, errors.New("LOCALAPPDATA unavailable")
	}
	path := filepath.Join(dir, "Veyra", "profiles.tsv")
	fail := errors.New("could not read local VeyShell profiles.tsv")
	fi, err := os.Lstat(path)
	if err != nil || !fi.Mode().IsRegular() || fi.Size() > 4<<20 {
		return nil, fail
	}
	f, err := os.Open(path)
	if err != nil {
		return nil, fail
	}
	defer f.Close()
	info, err := f.Stat()
	if err != nil || !os.SameFile(info, fi) {
		return nil, fail
	}
	data, err := io.ReadAll(io.LimitReader(f, (4<<20)+1))
	if err != nil || len(data) > 4<<20 {
		return nil, fail
	}
	return data, nil
}

func readSecret() (string, error) {
	fmt.Print("Recovery code (hidden): ")
	line, err := term.ReadPassword(int(os.Stdin.Fd()))
	fmt.Println()
	defer clear(line)
	if err != nil {
		return "", badKey
	}
	return string(line), nil
}

func confirm(word string) bool {
	fmt.Printf("Type %s to continue: ", word)
	var typed string
	_, err := fmt.Scanln(&typed)
	return err == nil && typed == word
}

func run(action string) error {
	if !term.IsTerminal(int(os.Stdin.Fd())) || !term.IsTerminal(int(os.Stdout.Fd())) {
		return errors.New("use an interactive console without redirection")
	}
	var data []byte
	var err error
	if action != "pull" {
		data, err = localProfiles()
		if err != nil {
			return err
		}
		if _, err = windowsBook(data, book{}); err != nil {
			return err
		}
	}
	var code string
	if action == "create" {
		var master [32]byte
		rand.Read(master[:])
		code = "vs1." + b64.EncodeToString(master[:])
		clear(master[:])
		fmt.Println("Keep this recovery code in a password manager. Anyone with it can read and replace your synced addresses.")
		fmt.Println(code)
		fmt.Println("Re-enter it to confirm you saved it. Do not share screenshots of this window.")
	}
	entered, err := readSecret()
	if err != nil || (action == "create" && entered != code) {
		return badKey
	}
	k, err := derive(entered)
	if err != nil {
		return err
	}
	defer clear(k.content)
	c := makeClient()
	defer c.CloseIdleConnections()
	var previous book
	var revision uint64
	if action != "create" {
		previous, revision, err = k.exchange(c, nil, 0)
		if err != nil {
			return err
		}
		fmt.Printf("Verified cloud revision %d with %d profiles.\n", revision, len(previous.Hosts))
	}
	if action == "pull" {
		if len(previous.Hosts) == 0 {
			return errors.New("empty vault, nothing to import")
		}
		path := fmt.Sprintf("VeyShell-profiles-%d.veyra", revision)
		fmt.Printf("Write %s in this directory? It contains unencrypted names, groups, hosts, ports and usernames.\n", path)
		if !confirm("EXPORT") {
			return nil
		}
		if err := exportBook(path, previous); err != nil {
			return err
		}
		fmt.Println("Local book unchanged. Verify the archive before importing. Windows Restore Book replaces your profiles and settings. Back up first.")
		return nil
	}
	next, err := windowsBook(data, previous)
	if err != nil {
		return err
	}
	fmt.Printf("Upload %d encrypted profiles to veyshell.tech? Only names, groups, hosts, ports and usernames are synced.\n", len(next.Hosts))
	if action == "push" {
		keep := make(map[string]bool)
		for _, p := range next.Hosts {
			keep[p.ID] = true
		}
		removed := 0
		for _, p := range previous.Hosts {
			if !keep[p.ID] {
				removed++
			}
		}
		fmt.Printf("REPLACE the entire cloud book. Removed or changed: %d. New or changed: %d. Pull a backup before replacing.\n", removed, len(next.Hosts)-(len(previous.Hosts)-removed))
		if !confirm(fmt.Sprintf("REPLACE-%d", revision)) {
			return nil
		}
	} else if !confirm("CREATE") {
		return nil
	}
	_, v, err := k.exchange(c, &next, revision)
	if err != nil {
		return err
	}
	fmt.Printf("Saved cloud revision %d. No local changes.\n", v)
	return nil
}

func main() {
	if len(os.Args) != 2 || (os.Args[1] != "create" && os.Args[1] != "push" && os.Args[1] != "pull") {
		fmt.Println("VeyShellSync create | push | pull")
		fmt.Println("create: upload a new encrypted book and pair devices using a recovery code")
		fmt.Println("push: explicitly replace the remote book with Windows profiles")
		fmt.Println("pull: export a separate .veyra archive in the current directory")
		fmt.Println("Run from a private folder. Never put the recovery code on the command line.")
		return
	}
	if err := run(os.Args[1]); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}
