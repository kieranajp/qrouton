package core

import (
	"os"
	"os/exec"
	"sync"
	"time"
	"unicode/utf16"
	"unsafe"

	"github.com/kieranajp/qrouton/internal/environ"
	"golang.org/x/sys/windows"
)

const (
	// procThreadAttributeJobList starts a child inside a job, so nothing it
	// spawns can escape between the two.
	procThreadAttributeJobList = 0x0002000D

	// idleShellProcesses is a waiting shell tab: qrouton's shell command and the
	// shell it runs.
	idleShellProcesses = 2

	killedExitCode = 1
)

type terminalFile = *console

var setConsoleCtrlHandler = windows.NewLazySystemDLL("kernel32.dll").NewProc("SetConsoleCtrlHandler")

// allowInterrupts clears an ignored Ctrl+C this process may have inherited, and
// would hand on to every terminal it starts.
var allowInterrupts = sync.OnceFunc(func() { _, _, _ = setConsoleCtrlHandler.Call(0, 0) })

type ptyChild struct {
	job windows.Handle
}

// console is a pseudoconsole and qrouton's ends of its pipes.
type console struct {
	in, out *os.File

	mu     sync.Mutex
	handle windows.Handle
	hungUp bool
}

func (c *console) Read(b []byte) (int, error)  { return c.out.Read(b) }
func (c *console) Write(b []byte) (int, error) { return c.in.Write(b) }

// hangUp closes the terminal, which tells everything on it to exit and ends the
// output. It can block until the output has been read.
func (c *console) hangUp() {
	c.mu.Lock()
	done := c.hungUp
	c.hungUp = true
	c.mu.Unlock()
	if !done {
		windows.ClosePseudoConsole(c.handle)
	}
}

func (c *console) close() {
	_ = c.in.Close()
	_ = c.out.Close()
}

func resizeTerminal(c terminalFile, cols, rows int) error {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.hungUp {
		return nil
	}
	return windows.ResizePseudoConsole(c.handle, coord(cols, rows))
}

func coord(cols, rows int) windows.Coord { return windows.Coord{X: int16(cols), Y: int16(rows)} }

// StartPTY starts argv under a pseudoconsole. unit names a systemd scope, which
// Windows has none of.
func StartPTY(argv, env []string, dir, _ string, cols, rows int) (*PTY, error) {
	allowInterrupts()
	file, inRead, outWrite, err := newConsole(cols, rows)
	if err != nil {
		return nil, err
	}
	job, err := newJob()
	var process windows.Handle
	if err == nil {
		if process, err = startInConsole(file.handle, job, argv, env, dir); err != nil {
			windows.CloseHandle(job)
		}
	}
	// The pseudoconsole holds its own copies, and the output never ends while
	// these stay open.
	windows.CloseHandle(inRead)
	windows.CloseHandle(outWrite)
	if err != nil {
		file.hangUp()
		file.close()
		return nil, err
	}
	p := &PTY{file: file, ptyChild: ptyChild{job: job},
		exited: make(chan struct{}), grace: terminateGrace, drain: terminateGrace}
	p.size.Store(&Size{Cols: cols, Rows: rows})
	go func() {
		code := waitExit(process)
		p.mu.Lock()
		p.result = processExit{code: code}
		p.mu.Unlock()
		close(p.exited)
		file.hangUp()
	}()
	return p, nil
}

func newConsole(cols, rows int) (c *console, inRead, outWrite windows.Handle, err error) {
	var inWrite, outRead windows.Handle
	if err := windows.CreatePipe(&inRead, &inWrite, nil, 0); err != nil {
		return nil, 0, 0, os.NewSyscallError("CreatePipe", err)
	}
	if err := windows.CreatePipe(&outRead, &outWrite, nil, 0); err != nil {
		windows.CloseHandle(inRead)
		windows.CloseHandle(inWrite)
		return nil, 0, 0, os.NewSyscallError("CreatePipe", err)
	}
	var handle windows.Handle
	if err := windows.CreatePseudoConsole(coord(cols, rows), inRead, outWrite, 0, &handle); err != nil {
		for _, pipe := range []windows.Handle{inRead, inWrite, outRead, outWrite} {
			windows.CloseHandle(pipe)
		}
		return nil, 0, 0, os.NewSyscallError("CreatePseudoConsole", err)
	}
	return &console{
		handle: handle,
		in:     os.NewFile(uintptr(inWrite), "conin"),
		out:    os.NewFile(uintptr(outRead), "conout"),
	}, inRead, outWrite, nil
}

// newJob is the process tree of one terminal. It dies with its last handle, so a
// workbench that crashes leaves no agent running.
func newJob() (windows.Handle, error) {
	job, err := windows.CreateJobObject(nil, nil)
	if err != nil {
		return 0, os.NewSyscallError("CreateJobObject", err)
	}
	limits := windows.JOBOBJECT_EXTENDED_LIMIT_INFORMATION{
		BasicLimitInformation: windows.JOBOBJECT_BASIC_LIMIT_INFORMATION{
			LimitFlags: windows.JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | windows.JOB_OBJECT_LIMIT_BREAKAWAY_OK,
		},
	}
	if _, err := windows.SetInformationJobObject(job, windows.JobObjectExtendedLimitInformation,
		uintptr(unsafe.Pointer(&limits)), uint32(unsafe.Sizeof(limits))); err != nil {
		windows.CloseHandle(job)
		return 0, os.NewSyscallError("SetInformationJobObject", err)
	}
	return job, nil
}

func startInConsole(terminal, job windows.Handle, argv, env []string, dir string) (windows.Handle, error) {
	path, err := environ.LookPath(argv[0])
	if err != nil {
		return 0, err
	}
	application, err := windows.UTF16PtrFromString(path)
	if err != nil {
		return 0, err
	}
	commandLine, err := windows.UTF16PtrFromString(windows.ComposeCommandLine(argv))
	if err != nil {
		return 0, err
	}
	var directory *uint16
	if dir != "" {
		if directory, err = windows.UTF16PtrFromString(dir); err != nil {
			return 0, err
		}
	}
	attributes, err := windows.NewProcThreadAttributeList(2)
	if err != nil {
		return 0, err
	}
	defer attributes.Delete()
	// The pseudoconsole attribute's value is the handle itself, not a pointer to it.
	if err := attributes.Update(windows.PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
		*(*unsafe.Pointer)(unsafe.Pointer(&terminal)), unsafe.Sizeof(terminal)); err != nil {
		return 0, err
	}
	if err := attributes.Update(procThreadAttributeJobList, unsafe.Pointer(&job), unsafe.Sizeof(job)); err != nil {
		return 0, err
	}
	startup := windows.StartupInfoEx{ProcThreadAttributeList: attributes.List()}
	startup.Cb = uint32(unsafe.Sizeof(startup))
	// Empty standard handles, or the child takes the workbench's log for its output.
	startup.Flags = windows.STARTF_USESTDHANDLES
	block := environmentBlock(env)
	var process windows.ProcessInformation
	if err := windows.CreateProcess(application, commandLine, nil, nil, false,
		windows.CREATE_UNICODE_ENVIRONMENT|windows.EXTENDED_STARTUPINFO_PRESENT,
		&block[0], directory, &startup.StartupInfo, &process); err != nil {
		return 0, &os.PathError{Op: "CreateProcess", Path: path, Err: err}
	}
	windows.CloseHandle(process.Thread)
	return process.Process, nil
}

func environmentBlock(env []string) []uint16 {
	var block []uint16
	for _, entry := range (&exec.Cmd{Env: env}).Environ() {
		block = append(block, utf16.Encode([]rune(entry))...)
		block = append(block, 0)
	}
	return append(block, 0, 0)
}

func waitExit(process windows.Handle) int {
	defer windows.CloseHandle(process)
	if _, err := windows.WaitForSingleObject(process, windows.INFINITE); err != nil {
		return -1
	}
	var code uint32
	if err := windows.GetExitCodeProcess(process, &code); err != nil {
		return -1
	}
	return int(int32(code))
}

// Foreground reports whether a shell tab is running anything. Windows names no
// foreground job, so a background one counts too. ok is false when the terminal
// could not be read.
func (p *PTY) Foreground() (busy, ok bool) {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.job == 0 {
		return false, false
	}
	running, err := jobProcesses(p.job)
	if err != nil {
		return false, false
	}
	return running > idleShellProcesses, true
}

// Stop ends the process tree: closing the terminal asks everything on it to
// exit, and the job ends whatever has not by the grace.
func (p *PTY) Stop() {
	members := jobMembers{}
	defer members.release()
	if job := p.end(members); job != 0 {
		windows.CloseHandle(job)
	}
}

// StopGroup is Stop that waits for every process the child spawned to exit too.
// ErrGroupNotDrained means one outlived the kill as well.
func (p *PTY) StopGroup() error {
	members := jobMembers{}
	job := p.end(members)
	defer members.release()
	if job == 0 {
		return nil
	}
	defer windows.CloseHandle(job)
	if members.drained(job, p.grace) {
		return nil
	}
	_ = windows.TerminateJobObject(job, killedExitCode)
	if !members.drained(job, p.drain) {
		return ErrGroupNotDrained
	}
	return nil
}

// end stops the child and answers the job its descendants may still be in, or 0
// for a terminal already stopped. members gains whoever is there before a kill.
func (p *PTY) end(members jobMembers) windows.Handle {
	p.mu.Lock()
	job, file := p.job, p.file
	p.job, p.file = 0, nil
	p.mu.Unlock()
	if job == 0 {
		return 0
	}
	go file.hangUp()
	select {
	case <-p.exited:
	case <-time.After(p.grace):
		members.collect(job)
		_ = windows.TerminateJobObject(job, killedExitCode)
		<-p.exited
	}
	file.close()
	return job
}

// jobMembers are the processes seen in a job, by pid. A job stops counting a
// process a moment before it has finished exiting, so each is waited on too.
type jobMembers map[uint32]windows.Handle

func (m jobMembers) drained(job windows.Handle, within time.Duration) bool {
	deadline := time.Now().Add(within)
	for {
		m.collect(job)
		if running, err := jobProcesses(job); err == nil && running == 0 && m.exited() {
			return true
		}
		if !time.Now().Before(deadline) {
			return false
		}
		time.Sleep(groupPollInterval)
	}
}

func (m jobMembers) collect(job windows.Handle) {
	var list jobProcessList
	// A job of more than the list holds still fills it, and reports an error.
	_ = windows.QueryInformationJobObject(job, windows.JobObjectBasicProcessIdList,
		uintptr(unsafe.Pointer(&list)), uint32(unsafe.Sizeof(list)), nil)
	for _, id := range list.IDs[:min(int(list.Listed), len(list.IDs))] {
		pid := uint32(id)
		if _, seen := m[pid]; seen {
			continue
		}
		if process, err := windows.OpenProcess(windows.SYNCHRONIZE, false, pid); err == nil {
			m[pid] = process
		}
	}
}

func (m jobMembers) exited() bool {
	for _, process := range m {
		if event, err := windows.WaitForSingleObject(process, 0); err != nil || event != windows.WAIT_OBJECT_0 {
			return false
		}
	}
	return true
}

func (m jobMembers) release() {
	for _, process := range m {
		windows.CloseHandle(process)
	}
}

// jobProcessList is JOBOBJECT_BASIC_PROCESS_ID_LIST with room for a large tree.
type jobProcessList struct {
	Assigned, Listed uint32
	IDs              [1024]uintptr
}

// jobAccounting is JOBOBJECT_BASIC_ACCOUNTING_INFORMATION.
type jobAccounting struct {
	TotalUserTime, TotalKernelTime            int64
	PeriodUserTime, PeriodKernelTime          int64
	PageFaults, Processes, Active, Terminated uint32
}

func jobProcesses(job windows.Handle) (int, error) {
	var info jobAccounting
	err := windows.QueryInformationJobObject(job, windows.JobObjectBasicAccountingInformation,
		uintptr(unsafe.Pointer(&info)), uint32(unsafe.Sizeof(info)), nil)
	return int(info.Active), err
}
