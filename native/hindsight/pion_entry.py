# SPDX-License-Identifier: MIT
"""Fixed one-operation entrypoint inside a hash-verified runtime bundle.

stdin: one bounded configuration, then negative-only {version:1,type:'revoke'} or
EOF. stdout operation-result precedes physical settlement; ONLY the final marker
plus captured process/five pipes/SQL/model joins may settle the host's receipt.
No HTTP server, dotenv, PATH Python, package/model download or credential ingress.
"""
import asyncio
import contextlib
import json
from pathlib import Path
import sys
import threading

_MAX=256*1024

def _line(stream):
    raw=stream.readline(_MAX+1)
    if len(raw)>_MAX or raw and not raw.endswith(b'\n'):raise ValueError('native input frame budget')
    if not raw:return None
    def unique(pairs):
        value={}
        for key,item in pairs:
            if key in value:raise ValueError('duplicate native input key')
            value[key]=item
        return value
    return json.loads(raw.decode('utf-8',errors='strict'),object_pairs_hook=unique,parse_constant=lambda value:(_ for _ in()).throw(ValueError('nonfinite native input')))

def _emit(value):
    raw=json.dumps(value,ensure_ascii=False,allow_nan=False,separators=(',',':')).encode('utf8')
    if len(raw)>64*1024:raise ValueError('native output frame budget')
    sys.__stdout__.buffer.write(raw+b'\n');sys.__stdout__.buffer.flush()


async def run(root,configuration,control,assert_current,control_state):
    from pion_rpc import PionRpc
    from pion_runtime import PionNativeRuntime
    rpc=PionRpc();runtime=None;success=False;joined=False
    await rpc.open()
    try:
        runtime=PionNativeRuntime(rpc,root/'python-packages'/'hindsight_api'/'alembic',configuration,assert_current)
        with contextlib.redirect_stdout(sys.stderr):
            await runtime.open();result=await runtime.execute()
        assert_current()
        from pion_service import _copy
        _emit({'version':1,'type':'operation-result','ok':True,'result':_copy(result,48*1024)})
        success=True
    except BaseException as error:
        # Type and code locations only: never error text, locals, source/body,
        # headers, provider trace or credentials. Host discards private stderr.
        locations=[];trace=error.__traceback__
        while trace is not None:
            locations.append({'file':Path(trace.tb_frame.f_code.co_filename).name,'line':trace.tb_lineno,'function':trace.tb_frame.f_code.co_name});trace=trace.tb_next
        print(json.dumps({'nativeErrorType':type(error).__name__,'locations':locations[-12:]},separators=(',',':')),file=sys.stderr,flush=True)
        _emit({'version':1,'type':'operation-result','ok':False,'error':'unavailable'})
    finally:
        # Host closes stdin after receiving the result. The negative-control
        # reader is a REAL owned thread; no daemon/detach/timeout-release.
        control.join()
        try:
            with contextlib.redirect_stdout(sys.stderr):
                if runtime is not None:await runtime.close()
                await rpc.close()
            # recall/tokenization may use asyncio.to_thread. asyncio.run would
            # join this executor only AFTER our settlement marker, falsely
            # reporting an unjoined worker despite a completed operation.
            # Join it explicitly, without a timeout/detach, before attestation.
            await asyncio.get_running_loop().shutdown_default_executor()
            joined=(runtime is None or not runtime.actual_pending) and not rpc.actual_pending and not rpc.quarantined and not control.is_alive()and not control_state['unknown']
            joined=joined and all(t is threading.main_thread()for t in threading.enumerate())
        except BaseException as error:
            joined=False
            locations=[];trace=error.__traceback__
            while trace is not None:
                locations.append({'file':Path(trace.tb_frame.f_code.co_filename).name,'line':trace.tb_lineno,'function':trace.tb_frame.f_code.co_name});trace=trace.tb_next
            print(json.dumps({'nativeCleanupErrorType':type(error).__name__,'locations':locations[-12:]},separators=(',',':')),file=sys.stderr,flush=True)
        if not joined:
            print(json.dumps({'nativeCleanupUnjoinedThreads':sum(t is not threading.main_thread()for t in threading.enumerate()),'rpcPending':rpc.actual_pending,'runtimePending':runtime.actual_pending if runtime else False},separators=(',',':')),file=sys.stderr,flush=True)
        _emit({'version':1,'type':'settled','ok':joined,'operationSucceeded':success,
               'threadsJoined':joined,'rpcPending':rpc.actual_pending,'runtimePending':runtime.actual_pending if runtime else False})
    return 0 if joined else 1


def main():
    # All paths are fixed relative to the host-verified entry. No path or module
    # root is accepted in configuration, environment discovery or renderer IPC.
    root=Path(__file__).resolve().parent.parent
    sys.path[:0]=[str(Path(__file__).resolve().parent),str(root/'python-packages')]
    import resource
    resource.setrlimit(resource.RLIMIT_AS,(6*1024**3,6*1024**3))
    initial=_line(sys.stdin.buffer)
    if type(initial)is not dict or set(initial)!={'version','type','configuration'}or type(initial['version'])is not int or initial['version']!=1 or initial['type']!='run':raise ValueError('native initial frame')
    state={'revoked':False,'unknown':False}
    def current():
        if state['revoked']or state['unknown']:raise PermissionError('native admission revoked')
    from urllib.parse import urlsplit
    e=initial['configuration']['embedding'];endpoint=urlsplit(e['baseUrl'])
    allowed=('127.0.0.1',endpoint.port)
    def audit(event,args):
        if event=='socket.connect':
            current()
            if len(args)<2 or type(args[1])is not tuple or args[1]!=allowed:raise PermissionError('unapproved Native network route')
        elif event in('socket.bind','subprocess.Popen','os.system','os.posix_spawn'):
            raise PermissionError('unapproved Native process/network discovery')
    sys.addaudithook(audit)  # first-party check, NOT an OS/native-extension sandbox.
    def watch():
        try:
            while True:
                value=_line(sys.stdin.buffer)
                if value is None:state['revoked']=True;return
                if type(value)is not dict or type(value.get('version'))is not int or value!={'version':1,'type':'revoke'}:raise ValueError('negative-only native control')
                state['revoked']=True
        except BaseException:state['unknown']=True;state['revoked']=True
    control=threading.Thread(target=watch,name='pion-native-control',daemon=False);control.start()
    try:return asyncio.run(run(root,initial['configuration'],control,current,state))
    finally:
        # No automatic restart, kill, lock recovery or success marker on failure.
        state['revoked']=True


if __name__=='__main__':raise SystemExit(main())
