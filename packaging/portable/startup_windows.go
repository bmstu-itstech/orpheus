// Native controls: the splash runs before Qt and the C++ runtime are extracted.
package main

import (
	"runtime"
	"strconv"
	"sync"
	"syscall"
	"time"
	"unsafe"
)

var (
	user32      = syscall.NewLazyDLL("user32.dll")
	create      = user32.NewProc("CreateWindowExW")
	send        = user32.NewProc("SendMessageW")
	visible     = user32.NewProc("IsWindowVisible")
	threadPID   = user32.NewProc("GetWindowThreadProcessId")
	windowRect  = user32.NewProc("GetWindowRect")
	enumWindows = user32.NewProc("EnumWindows")
	splash      struct {
		sync.Mutex
		status         string
		percent, pid   int
		started, shown bool
		stop, done     chan struct{}
	}
)

func wide(s string) *uint16 { p, _ := syscall.UTF16PtrFromString(s); return p }
func ptr(p *uint16) uintptr { return uintptr(unsafe.Pointer(p)) }
func control(class, title string, style uintptr, x, y, w, h int, parent uintptr) uintptr {
	cl, tx := wide(class), wide(title)
	result, _, _ := create.Call(0, ptr(cl), ptr(tx), style, uintptr(x), uintptr(y), uintptr(w), uintptr(h), parent, 0, 0, 0)
	runtime.KeepAlive(cl)
	runtime.KeepAlive(tx)
	return result
}

func init() {
	beginStartup = func() {
		splash.started = true
		splash.stop = make(chan struct{})
		splash.done = make(chan struct{})
		go splashLoop()
	}
	reportStartup = func(n int, s string) { splash.Lock(); splash.percent, splash.status = n, s; splash.Unlock() }
	waitForWindow = func(pid int) { splash.Lock(); splash.pid = pid; splash.Unlock() }
	endStartup = func() {
		if splash.started {
			close(splash.stop)
			<-splash.done
		}
	}
	startupError = func(err error) {
		if splash.started && !splash.shown {
			msg, title := wide("Не удалось запустить Orpheus:\n"+err.Error()), wide("Orpheus Portable")
			user32.NewProc("MessageBoxW").Call(0, ptr(msg), ptr(title), 0x10)
			runtime.KeepAlive(msg)
			runtime.KeepAlive(title)
		}
	}
}

func splashLoop() {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	defer close(splash.done)
	syscall.NewLazyDLL("comctl32.dll").NewProc("InitCommonControls").Call()
	metric := user32.NewProc("GetSystemMetrics")
	sw, _, _ := metric.Call(0)
	sh, _, _ := metric.Call(1)
	const w, h = 510, 154
	win := control("STATIC", "Запуск Orpheus", 0x00c00000, (int(sw)-w)/2, (int(sh)-h)/2, w, h, 0)
	if win == 0 {
		return
	}
	defer user32.NewProc("DestroyWindow").Call(win)
	const child = 0x50000000
	label := control("STATIC", "Подготавливаем запуск…", child, 20, 18, 456, 24, win)
	bar := control("msctls_progress32", "", child, 20, 54, 407, 20, win)
	value := control("STATIC", "0 %", child, 439, 54, 52, 22, win)
	font, _, _ := syscall.NewLazyDLL("gdi32.dll").NewProc("GetStockObject").Call(17)
	for _, c := range []uintptr{label, value} {
		send.Call(c, 0x30, font, 1)
	}
	user32.NewProc("ShowWindow").Call(win, 5)
	user32.NewProc("UpdateWindow").Call(win)
	peek, translate, dispatch := user32.NewProc("PeekMessageW"), user32.NewProc("TranslateMessage"), user32.NewProc("DispatchMessageW")
	setText := func(hwnd uintptr, s string) { v := wide(s); send.Call(hwnd, 0x0c, 0, ptr(v)); runtime.KeepAlive(v) }
	pid := 0
	found := false
	callback := syscall.NewCallback(func(hwnd, unused uintptr) uintptr {
		var id uint32
		threadPID.Call(hwnd, uintptr(unsafe.Pointer(&id)))
		if int(id) == pid {
			v, _, _ := visible.Call(hwnd)
			var bounds [4]int32
			windowRect.Call(hwnd, uintptr(unsafe.Pointer(&bounds)))
			if v != 0 && bounds[2]-bounds[0] > 100 && bounds[3]-bounds[1] > 80 {
				found = true
				return 0
			}
		}
		return 1
	})
	tick := time.NewTicker(80 * time.Millisecond)
	defer tick.Stop()
	last, status := -1, ""
	for {
		var msg [8]uintptr // aligned storage for MSG on Win64
		m := uintptr(unsafe.Pointer(&msg))
		for {
			ok, _, _ := peek.Call(m, 0, 0, 0, 1)
			if ok == 0 {
				break
			}
			translate.Call(m)
			dispatch.Call(m)
		}
		splash.Lock()
		n, s := splash.percent, splash.status
		pid = splash.pid
		splash.Unlock()
		if pid != 0 {
			enumWindows.Call(callback, 0)
			if found {
				n, s = 100, "Окно Orpheus открыто"
				splash.shown = true
			}
		}
		if n != last {
			send.Call(bar, 0x402, uintptr(n), 0)
			setText(value, strconv.Itoa(n)+" %")
			last = n
		}
		if s != "" && s != status {
			setText(label, s)
			status = s
		}
		select {
		case <-splash.stop:
			return
		case <-tick.C:
		}
		if found {
			return
		}
	}
}
