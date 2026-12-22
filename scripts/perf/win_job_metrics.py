"""Measure a suspended child in its own Windows job, including short-lived processes."""
import _winapi
import ctypes as C
from ctypes import wintypes as W
import subprocess
import time

k = C.WinDLL("kernel32", use_last_error=True)
SZ, I64, U32 = C.c_size_t, C.c_int64, W.DWORD

class BasicLimits(C.Structure):
    _fields_ = [("proc", I64), ("job", I64), ("flags", U32),
                ("min_ws", SZ), ("max_ws", SZ), ("active", U32),
                ("aff", SZ), ("priority", U32), ("sched", U32)]

class Extended(C.Structure):
    _fields_ = [("basic", BasicLimits), ("io", C.c_uint64 * 6),
                ("proc_limit", SZ), ("job_limit", SZ),
                ("peak_proc", SZ), ("peak_job", SZ)]

class Accounting(C.Structure):
    _fields_ = [("user", I64), ("kernel", I64), ("prev_user", I64), ("prev_kernel", I64),
                ("faults", U32), ("total", U32), ("active", U32), ("terminated", U32)]

def bind(name, result, *args):
    f = getattr(k, name)
    f.restype, f.argtypes = result, list(args)
    return f

create_job = bind("CreateJobObjectW", W.HANDLE, W.LPVOID, W.LPCWSTR)
assign = bind("AssignProcessToJobObject", W.BOOL, W.HANDLE, W.HANDLE)
resume = bind("ResumeThread", U32, W.HANDLE)
query = bind("QueryInformationJobObject", W.BOOL, W.HANDLE, C.c_int, W.LPVOID, U32, W.LPVOID)

def check(result):
    if not result:
        raise C.WinError(C.get_last_error())
    return result

def measured(args, cwd):
    job = check(create_job(None, None))
    hp = ht = None
    finished = False
    try:
        # Start suspended to charge all allocations/CPU to the job from first instruction.
        cmd = subprocess.list2cmdline([str(a) for a in args])
        start = time.perf_counter_ns()
        hp, ht, *_ = _winapi.CreateProcess(None, cmd, None, None, False, 4,
                                           None, str(cwd), subprocess.STARTUPINFO())
        check(assign(job, hp))
        if resume(ht) == 0xffffffff:
            raise C.WinError(C.get_last_error())
        if _winapi.WaitForSingleObject(hp, 120000) != 0:
            raise TimeoutError(cmd)
        elapsed = (time.perf_counter_ns() - start) / 1e6
        finished = True
        rc = _winapi.GetExitCodeProcess(hp)
        if rc:
            raise subprocess.CalledProcessError(rc, cmd)
        acc, ext = Accounting(), Extended()
        for cls, obj in ((1, acc), (9, ext)):
            check(query(job, cls, C.byref(obj), C.sizeof(obj), None))
        if not ext.peak_proc:
            raise RuntimeError("no peak commit measurement")
        return {"wall_ms": elapsed, "cpu_ms": (acc.user + acc.kernel) / 10000,
                "peak_commit_mib": ext.peak_proc / 1048576}
    finally:
        if hp is not None and not finished:
            _winapi.TerminateProcess(hp, 1)
            _winapi.WaitForSingleObject(hp, 5000)
        for h in (ht, hp, job):
            if h is not None:
                _winapi.CloseHandle(h)
