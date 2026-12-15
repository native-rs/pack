"""Measure an isolated Windows process tree without attributing runner memory to it.

CPU is Job Object lifetime user+kernel accounting, including terminated children.
RAM is max sampled sum of live process working sets; sharing is double-counted
and a very short process can be missed. For a single process additionally use
its OS-maintained PeakWorkingSetSize. Job peak commit is NOT a working set.
"""
import ctypes as C
from ctypes import wintypes as W
import _winapi
import msvcrt
import os
import subprocess
import time

k32 = C.WinDLL("kernel32", use_last_error=True)
psapi = C.WinDLL("psapi", use_last_error=True)
SIZE = C.c_size_t
PTR = C.c_void_p

class Accounting(C.Structure):
    _fields_ = [(name,C.c_int64) for name in (
        "TotalUserTime","TotalKernelTime","ThisPeriodTotalUserTime","ThisPeriodTotalKernelTime"
    )] + [(name,W.DWORD) for name in ("TotalPageFaultCount","TotalProcesses","ActiveProcesses","TotalTerminatedProcesses")]

class Memory(C.Structure):
    _fields_ = [("cb",W.DWORD),("PageFaultCount",W.DWORD)] + [(name,SIZE) for name in (
        "PeakWorkingSetSize","WorkingSetSize","QuotaPeakPagedPoolUsage","QuotaPagedPoolUsage",
        "QuotaPeakNonPagedPoolUsage","QuotaNonPagedPoolUsage","PagefileUsage","PeakPagefileUsage",
    )]

def bind(lib,name,result,*args):
    method = getattr(lib,name)
    method.restype = result
    method.argtypes = args
    return method

create_job = bind(k32,"CreateJobObjectW",W.HANDLE,PTR,W.LPCWSTR)
assign_job = bind(k32,"AssignProcessToJobObject",W.BOOL,W.HANDLE,W.HANDLE)
query_job = bind(k32,"QueryInformationJobObject",W.BOOL,W.HANDLE,C.c_int,PTR,W.DWORD,PTR)
terminate_job = bind(k32,"TerminateJobObject",W.BOOL,W.HANDLE,W.UINT)
resume = bind(k32,"ResumeThread",W.DWORD,W.HANDLE)
open_proc = bind(k32,"OpenProcess",W.HANDLE,W.DWORD,W.BOOL,W.DWORD)
get_mem = bind(psapi,"GetProcessMemoryInfo",W.BOOL,W.HANDLE,C.POINTER(Memory),W.DWORD)

def status(job):
    acc = Accounting()
    if not query_job(job,1,C.byref(acc),C.sizeof(acc),None):
        raise C.WinError(C.get_last_error())
    return acc

def process_ids(job):
    # JOBOBJECT_BASIC_PROCESS_ID_LIST, class 3. It uses ULONG_PTR for PIDs.
    for capacity in (16,64,256):
        class Pids(C.Structure):
            _fields_ = [("assigned",W.DWORD),("count",W.DWORD),("ids",SIZE * capacity)]
        buf = Pids()
        if query_job(job,3,C.byref(buf),C.sizeof(buf),None):
            return list(buf.ids[:buf.count])
        if C.get_last_error() != 234:
            raise C.WinError(C.get_last_error())
    raise RuntimeError("The fixed CLI benchmark opened more than 256 processes")

def memory(handle):
    counters = Memory()
    counters.cb = C.sizeof(counters)
    if get_mem(handle,C.byref(counters),C.sizeof(counters)):
        return counters.WorkingSetSize,counters.PeakWorkingSetSize
    return 0,0

def measure(cmd, cwd):
    job = create_job(None,None)
    if not job:
        raise C.WinError(C.get_last_error())
    process = thread = None
    assigned = False
    completed = False
    try:
        # Start suspended so even a short-lived root is charged to this job.
        # Explicit handle list restricts inheritance to the two NUL handles.
        with open(os.devnull,"rb") as source, open(os.devnull,"wb") as sink:
            h_in,h_out = (msvcrt.get_osfhandle(f.fileno()) for f in (source,sink))
            handles = [h_in,h_out]
            for handle in handles:
                os.set_handle_inheritable(handle,True)
            info = subprocess.STARTUPINFO(dwFlags=_winapi.STARTF_USESTDHANDLES,
                     hStdInput=h_in,hStdOutput=h_out,hStdError=h_out,lpAttributeList={"handle_list":handles})
            start = time.perf_counter_ns()
            try:
                process,thread,pid,_ = _winapi.CreateProcess(cmd[0],subprocess.list2cmdline(cmd),
                    None,None,True,0x00000004|_winapi.CREATE_NO_WINDOW,None,str(cwd),info)
            finally:
                for handle in handles:
                    os.set_handle_inheritable(handle,False)
        if not assign_job(job,process):
            raise C.WinError(C.get_last_error())
        assigned = True
        if resume(thread) == 0xffffffff:
            raise C.WinError(C.get_last_error())
        peak_tree = peak_root = 0
        complete_ns = None
        while True:
            result = _winapi.WaitForSingleObject(process,5)
            if result == _winapi.WAIT_OBJECT_0:
                complete_ns = complete_ns or time.perf_counter_ns()
            acc = status(job)
            if not acc.ActiveProcesses and complete_ns:
                end = complete_ns if acc.TotalProcesses == 1 else time.perf_counter_ns()
                break
            if (time.perf_counter_ns()-start)/1e9 > 240:
                raise TimeoutError("CLI benchmark exceeded 240 seconds")
            current_tree = 0
            for member in process_ids(job):
                handle = process if member == pid else open_proc(0x1000|0x0010,False,member)
                if handle:
                    used,peak = memory(handle)
                    current_tree += used
                    if member == pid:
                        peak_root = max(peak_root,peak)
                    else:
                        _winapi.CloseHandle(handle)
            peak_tree = max(peak_tree,current_tree)
            if complete_ns:
                time.sleep(0.005)
        peak_root = max(peak_root,memory(process)[1])
        if acc.TotalProcesses == 1:
            peak_tree = max(peak_tree,peak_root)
        result = _winapi.GetExitCodeProcess(process)
        if result:
            raise RuntimeError(f"{os.path.basename(cmd[0])} exited {result}")
        if not peak_tree:
            raise RuntimeError("No process working set could be measured")
        completed = True
        return (end-start)/1e6, peak_tree//1024, (acc.TotalUserTime+acc.TotalKernelTime)/10000, acc.TotalProcesses
    finally:
        if not completed:
            if assigned:
                terminate_job(job,124)
            elif process:
                _winapi.TerminateProcess(process,124)
        if thread:
            _winapi.CloseHandle(thread)
        if process:
            _winapi.CloseHandle(process)
        _winapi.CloseHandle(job)
