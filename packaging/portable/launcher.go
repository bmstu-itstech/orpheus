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

// Set by pack.py to the digest of this exact embedded archive.
var payloadID string

// Platform UI hooks. CLI runs keep their existing stdout/stderr behaviour.
var beginStartup = func() {}
var reportStartup = func(percent int, status string) {}
var waitForWindow = func(pid int) {}
var endStartup = func() {}
var startupError = func(err error) {}

type archiveProgress struct {
	io.Reader
	total, read   int64
	component     string
	last          int
	lastComponent string
}

func (p *archiveProgress) Read(b []byte) (int, error) {
	n, err := p.Reader.Read(b)
	p.read += int64(n)
	percent := 3 + int(90*p.read/p.total)
	if percent != p.last || p.component != p.lastComponent {
		reportStartup(percent, p.component)
		p.last, p.lastComponent = percent, p.component
	}
	return n, err
}

func runtimeDir() (string, func(), error) {
	if runtime.GOOS == "darwin" && len(payloadID) == 64 {
		if cache, err := os.UserCacheDir(); err == nil {
			base := filepath.Join(cache, "Orpheus", "portable-runtime")
			if err := os.MkdirAll(base, 0700); err == nil {
				dst := filepath.Join(base, payloadID)
				ready := func() bool {
					info, err := os.Stat(filepath.Join(dst, "Orpheus.app", "Contents", "MacOS", "orpheus"))
					return err == nil && info.Mode().IsRegular() && info.Mode().Perm()&0111 != 0
				}
				if ready() {
					reportStartup(94, "Используем уже подготовленные компоненты этой версии")
					return dst, func() {}, nil
				}
				if stage, err := os.MkdirTemp(base, ".unpacking-"); err == nil {
					defer os.RemoveAll(stage)
					fmt.Fprintln(os.Stderr, "Orpheus: подготовка первого запуска этой версии…")
					if err := unpack(stage); err != nil {
						return "", nil, err
					}
					// Publish only a complete runtime. Simultaneous launches can share the winner.
					if err := os.Rename(stage, dst); err == nil || ready() {
						return dst, func() {}, nil
					}
				}
			}
		}
	}
	dir, err := os.MkdirTemp("", "Orpheus-session-")
	if err != nil {
		return "", nil, err
	}
	if err := unpack(dir); err != nil {
		os.RemoveAll(dir)
		return "", nil, err
	}
	return dir, func() { os.RemoveAll(dir) }, nil
}

// Extract on a native filesystem: FAT/exFAT USB sticks do not support the
// symlinks in Qt frameworks and LibreOffice. Only application state lives on USB.
func unpack(dir string) error {
	f, err := payload.Open("payload.tgz")
	if err != nil {
		return err
	}
	defer f.Close()
	info, err := f.Stat()
	if err != nil {
		return err
	}
	if info.Size() == 0 {
		return fmt.Errorf("empty portable archive")
	}
	progress := &archiveProgress{Reader: f, total: info.Size(), component: "Открываем встроенный архив"}
	z, err := gzip.NewReader(progress)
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
		switch strings.SplitN(h.Name, "/", 2)[0] {
		case "bin", "Orpheus.app":
			progress.component = "Распаковываем Orpheus и библиотеки интерфейса Qt"
		case "office":
			progress.component = "Распаковываем LibreOffice для презентаций"
		case "tools", "share":
			progress.component = "Готовим инструменты для видео и PDF"
		default:
			progress.component = "Извлекаем файлы приложения"
		}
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
	gui := true
	for _, arg := range os.Args[1:] {
		switch arg {
		case "--headless", "-h", "--help", "--version":
			gui = false
		}
	}
	if gui {
		beginStartup()
		defer endStartup()
	}
	reportStartup(1, "Готовим папки проекта и настроек")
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
	reportStartup(2, "Готовим переносную среду")
	dir, cleanup, err := runtimeDir()
	if err != nil {
		return err
	}
	defer cleanup()
	bin, office := "bin/orpheus.exe", "office/program/soffice.exe"
	switch runtime.GOOS {
	case "darwin":
		bin, office = "Orpheus.app/Contents/MacOS/orpheus", "office/Contents/MacOS/soffice"
	case "linux":
		bin, office = "AppDir/AppRun", "office/program/soffice"
	}
	tools := filepath.Join(dir, "tools")
	officePath := filepath.Join(dir, filepath.FromSlash(office))
	cmd := exec.Command(filepath.Join(dir, filepath.FromSlash(bin)), os.Args[1:]...)
	cmd.Stdin, cmd.Stdout, cmd.Stderr = os.Stdin, os.Stdout, os.Stderr
	cmd.Env = os.Environ()
	env := map[string]string{
		"ORPHEUS_PORTABLE_ROOT": root,
		"TMPDIR":                filepath.Join(root, "tmp"), "TMP": filepath.Join(root, "tmp"), "TEMP": filepath.Join(root, "tmp"),
		"XDG_CONFIG_HOME":       filepath.Join(root, "config"), "XDG_CACHE_HOME": filepath.Join(root, "cache"),
		"XDG_STATE_HOME":        filepath.Join(root, "state"), "XDG_DATA_HOME": filepath.Join(root, "data"),
		"QML_DISK_CACHE_PATH":   filepath.Join(root, "cache", "qml"),
	}
	if _, err := os.Stat(tools); err == nil {
		env["PATH"] = tools + string(os.PathListSeparator) + os.Getenv("PATH")
		exe := ""
		if runtime.GOOS == "windows" {
			exe = ".exe"
		}
		if _, err := os.Stat(filepath.Join(tools, "ffmpeg"+exe)); err == nil {
			env["ORPHEUS_FFMPEG"] = tools
		}
		if _, err := os.Stat(filepath.Join(tools, "pdftoppm"+exe)); err == nil {
			env["ORPHEUS_POPPLER"] = tools
		}
	}
	if _, err := os.Stat(officePath); err == nil {
		env["ORPHEUS_SOFFICE"] = officePath
	}
	popplerData := filepath.Join(dir, "share", "poppler")
	if _, err := os.Stat(popplerData); err == nil {
		env["POPPLER_DATADIR"] = popplerData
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
	reportStartup(96, "Настраиваем пути к библиотекам и инструментам")
	if err := cmd.Start(); err != nil {
		return err
	}
	reportStartup(98, "Запускаем Orpheus · ожидаем окно приложения")
	waitForWindow(cmd.Process.Pid)
	return cmd.Wait()
}

func main() {
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, "Orpheus Portable:", strings.TrimSpace(err.Error()))
		startupError(err)
		var e *exec.ExitError
		if errors.As(err, &e) && e.ExitCode() > 0 {
			os.Exit(e.ExitCode())
		}
		os.Exit(1)
	}
}
