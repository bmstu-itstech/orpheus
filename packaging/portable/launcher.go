// Native, installation-free launcher. Build with pack.py, not go install.
package main

import (
	"archive/tar"
	"compress/gzip"
	"embed"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
)

//go:embed payload.tgz
var payload embed.FS

// Extract on a native filesystem: FAT/exFAT USB sticks do not support the
// symlinks in Qt frameworks and LibreOffice. Only application state lives on USB.
func unpack(dir string) error {
	f, err := payload.Open("payload.tgz")
	if err != nil {
		return err
	}
	defer f.Close()
	z, err := gzip.NewReader(f)
	if err != nil {
		return err
	}
	defer z.Close()
	t := tar.NewReader(z)
	links := map[string]string{}
	for {
		h, err := t.Next()
		if err == io.EOF {
			break
		}
		if err != nil {
			return err
		}
		n := filepath.FromSlash(h.Name)
		if !filepath.IsLocal(n) {
			return fmt.Errorf("invalid payload path: %q", n)
		}
		p := filepath.Join(dir, n)
		switch h.Typeflag {
		case tar.TypeDir:
			if err = os.MkdirAll(p, 0700); err != nil {
				return err
			}
		case tar.TypeReg:
			if err = os.MkdirAll(filepath.Dir(p), 0700); err != nil {
				return err
			}
			out, err := os.OpenFile(p, os.O_CREATE|os.O_EXCL|os.O_WRONLY, os.FileMode(h.Mode)&0777)
			if err != nil {
				return err
			}
			_, err = io.Copy(out, t)
			cerr := out.Close()
			if err != nil {
				return err
			}
			if cerr != nil {
				return cerr
			}
		case tar.TypeSymlink:
			if filepath.IsAbs(h.Linkname) || !filepath.IsLocal(filepath.Join(filepath.Dir(n), filepath.FromSlash(h.Linkname))) {
				return fmt.Errorf("invalid link: %s", n)
			}
			links[p] = h.Linkname
		default:
			return fmt.Errorf("unsupported payload entry: %s", n)
		}
	}
	for p, target := range links {
		if err := os.Symlink(target, p); err != nil {
			return err
		}
	}
	return nil
}

func run() error {
	me, err := os.Executable()
	if err != nil {
		return err
	}
	me, err = filepath.EvalSymlinks(me)
	if err != nil {
		return err
	}
	root := filepath.Join(filepath.Dir(me), "OrpheusData")
	if override := os.Getenv("ORPHEUS_PORTABLE_ROOT"); override != "" {
		root, err = filepath.Abs(override)
		if err != nil {
			return err
		}
	}
	for _, d := range []string{"config", "logs", "Shows", "cache", "tmp", "home", "data", "state"} {
		if err := os.MkdirAll(filepath.Join(root, d), 0700); err != nil {
			return fmt.Errorf("portable media must be writable: %w", err)
		}
	}
	// Own only this unique session directory. Do not remove any pre-existing files.
	dir, err := os.MkdirTemp("", "Orpheus-session-")
	if err != nil {
		return err
	}
	defer os.RemoveAll(dir)
	if err := unpack(dir); err != nil {
		return err
	}
	bin, office := "bin/orpheus.exe", "office/program/soffice.exe"
	switch runtime.GOOS {
	case "darwin":
		bin, office = "Orpheus.app/Contents/MacOS/orpheus", "office/Contents/MacOS/soffice"
	case "linux":
		bin, office = "AppDir/AppRun", "office/program/soffice"
	}
	tools := filepath.Join(dir, "tools")
	cmd := exec.Command(filepath.Join(dir, filepath.FromSlash(bin)), os.Args[1:]...)
	cmd.Stdin, cmd.Stdout, cmd.Stderr = os.Stdin, os.Stdout, os.Stderr
	cmd.Env = os.Environ()
	env := map[string]string{
		"ORPHEUS_PORTABLE_ROOT": root, "ORPHEUS_FFMPEG": tools, "ORPHEUS_POPPLER": tools,
		"ORPHEUS_SOFFICE": filepath.Join(dir, filepath.FromSlash(office)),
		"PATH":            tools + string(os.PathListSeparator) + os.Getenv("PATH"),
		"TMPDIR":          filepath.Join(root, "tmp"), "TMP": filepath.Join(root, "tmp"), "TEMP": filepath.Join(root, "tmp"),
		"XDG_CONFIG_HOME": filepath.Join(root, "config"), "XDG_CACHE_HOME": filepath.Join(root, "cache"),
		"XDG_STATE_HOME": filepath.Join(root, "state"), "XDG_DATA_HOME": filepath.Join(root, "data"),
		"QML_DISK_CACHE_PATH": filepath.Join(root, "cache", "qml"),
		"POPLER_DATADIR":      filepath.Join(dir, "share", "poppler"),
	}
	if runtime.GOOS == "windows" {
		env["APPDATA"] = filepath.Join(root, "config")
		env["LOCALAPPDATA"] = filepath.Join(root, "data")
	}
	if runtime.GOOS != "windows" {
		env["HOME"] = filepath.Join(root, "home")
	}
	if runtime.GOOS == "linux" && os.Getenv("XAUTHORITY") == "" {
		env["XAUTHORITY"] = filepath.Join(os.Getenv("HOME"), ".Xauthority")
	}
	for k, v := range env {
		cmd.Env = append(cmd.Env, k+"="+v)
	}
	return cmd.Run()
}

func main() {
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, "Orpheus Portable:", strings.TrimSpace(err.Error()))
		var e *exec.ExitError
		if errors.As(err, &e) && e.ExitCode() > 0 {
			os.Exit(e.ExitCode())
		}
		os.Exit(1)
	}
}
