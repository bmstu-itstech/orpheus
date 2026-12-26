package main

import (
	_ "embed"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
)

//go:embed splash
var cocoaSplash []byte

func init() {
	var pipe io.WriteCloser
	beginStartup = func() {
		dir, err := os.MkdirTemp("", "Orpheus-start-")
		if err != nil {
			return
		}
		path := filepath.Join(dir, "splash")
		if os.WriteFile(path, cocoaSplash, 0700) != nil {
			os.RemoveAll(dir)
			return
		}
		cmd := exec.Command(path)
		p, err := cmd.StdinPipe()
		if err != nil {
			os.RemoveAll(dir)
			return
		}
		if err := cmd.Start(); err != nil {
			p.Close()
			os.RemoveAll(dir)
			return
		}
		pipe = p
		go func() { cmd.Wait(); os.RemoveAll(dir) }()
	}
	reportStartup = func(n int, s string) {
		if pipe != nil {
			fmt.Fprintf(pipe, "%d\t%s\n", n, s)
		}
	}
	waitForWindow = func(pid int) {
		if pipe != nil {
			fmt.Fprintf(pipe, "pid\t%d\n", pid)
		}
	}
	endStartup = func() {
		if pipe != nil {
			pipe.Close()
		}
	}
}
