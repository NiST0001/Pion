# SPDX-License-Identifier: MIT
"""Private inherited-FD RPC. Import/construction is inert; explicit open only.

FD3 writes requests, FD4 reads replies. No socket listener, URL, credential, auth,
model, implicit retry or process/PG stop. Framing/correlation are not authentication:
the host must capture this first-party process/channel and admit its exact operation.
"""
from __future__ import annotations
import asyncio
import concurrent.futures
import json
import os
import stat
import struct
import threading
from pion_database import KnownRpcError, UnknownSqlWork

_MAX = 8 * 1024 * 1024


def _pairs(pairs):
    value = {}
    for key, item in pairs:
        if key in value:
            raise ValueError("duplicate response key")
        value[key] = item
    return value


def _constant(_):
    raise ValueError("nonfinite response")


class PionRpc:
    def __init__(self):
        self._loop = None
        self._writer = None
        self._reader = None
        self._write_fd = self._read_fd = None
        self._next_id = 1
        self._pending = {}
        self._writes = set()
        self._unknown = False
        self._closing = False
        self._close_task = None
        self._read_ended = None
    @property
    def actual_pending(self):
        return self._unknown or self._write_fd is not None or self._read_fd is not None or bool(self._pending or self._writes) or self._reader is not None and self._reader.is_alive()
    @property
    def quarantined(self):
        return self._unknown
    async def open(self, *, request_fd=3, response_fd=4):
        if self._loop is not None or self._closing or type(request_fd) is not int or type(response_fd) is not int or (request_fd, response_fd) != (3,4):
            raise ValueError("one captured fixed-FD open required")
        # Do not accept regular files, arbitrary paths, user sockets or discovered FDs.
        for fd in (request_fd, response_fd):
            mode = os.fstat(fd).st_mode
            if not (stat.S_ISFIFO(mode) or stat.S_ISSOCK(mode)):
                raise ValueError("inherited pipe required")
        # These two descriptors belong exclusively to this captured bootstrap.
        # Do not depend on libuv/platform inherited nonblocking defaults in the
        # owned OS-read/write threads, and never change stdin/user/global sockets.
        for fd in (request_fd, response_fd):
            os.set_blocking(fd, True)
        self._loop = asyncio.get_running_loop()
        self._write_fd, self._read_fd = request_fd, response_fd
        self._read_ended = asyncio.Event()
        self._writer = concurrent.futures.ThreadPoolExecutor(max_workers=1, thread_name_prefix="pion-rpc-write")
        self._reader = threading.Thread(target=self._read_loop, name="pion-rpc-read", daemon=False)
        self._reader.start()
    def _read_exactly(self, size):
        result = bytearray()
        while len(result) < size:
            chunk = os.read(self._read_fd, min(65536, size - len(result)))
            if not chunk:
                if not result:
                    return None
                raise OSError("truncated response")
            result.extend(chunk)
        return bytes(result)
    def _read_loop(self):
        try:
            while True:
                header = self._read_exactly(4)
                if header is None:
                    self._loop.call_soon_threadsafe(self._eof)
                    break
                size = struct.unpack(">I", header)[0]
                if not 0 < size <= _MAX:
                    raise ValueError("response frame budget")
                body = self._read_exactly(size)
                if body is None:
                    raise OSError("truncated response")
                response = json.loads(body.decode("utf-8", "strict"), object_pairs_hook=_pairs, parse_constant=_constant)
                self._loop.call_soon_threadsafe(self._deliver, response)
        except BaseException:
            self._loop.call_soon_threadsafe(self._fail)
        finally:
            self._loop.call_soon_threadsafe(self._read_ended.set)
    def _fail(self):
        self._unknown = True
        for future in tuple(self._pending.values()):
            if not future.done():
                future.set_exception(UnknownSqlWork("RPC response/transport unknown"))
                # Retrieve the exception even if the write itself failed first;
                # keep the correlation/unknown slot, not a false free receipt.
                future.add_done_callback(lambda done: done.exception())
    def _eof(self):
        if not self._closing or self._pending:
            self._fail()
    def _deliver(self, response):
        try:
            if type(response) is not dict or type(response.get("version")) is not int or response.get("version") != 1 or type(response.get("id")) is not int or type(response.get("ok")) is not bool:
                raise ValueError("response envelope")
            good = response["ok"]
            if set(response) != {"version", "id", "ok", "result" if good else "error"}:
                raise ValueError("response fields")
            future = self._pending.get(response["id"])
            if future is None or future.done():
                raise ValueError("unsolicited/replayed response")
            if good:
                future.set_result(response["result"])
            else:
                error = response["error"]
                if type(error) is not dict or error.get("code") not in ("sql-error", "denied", "busy", "invalid-request", "quarantined") or set(error) - {"code", "sqlState"}:
                    raise ValueError("response error")
                state = error.get("sqlState")
                if error["code"] == "sql-error":
                    if type(state) is not str or len(state) != 5 or any(c not in "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ" for c in state):
                        raise ValueError("SQLSTATE")
                elif "sqlState" in error:
                    raise ValueError("unexpected SQLSTATE")
                future.set_exception(KnownRpcError(error["code"], state))
        except BaseException:
            self._fail()
    def _write_all(self, packet):
        position = 0
        while position < len(packet):
            count = os.write(self._write_fd, memoryview(packet)[position:])
            if count <= 0:
                raise OSError("unknown request write")
            position += count
    async def request(self, operation, payload):
        # A caller cancellation cannot cancel a queued/running write or detach the
        # response. The owned inner task remains and is joined before propagation.
        task = asyncio.create_task(self._request(operation, payload))
        return await self._join(task)
    async def _join(self, task):
        cancelled = False
        while True:
            try:
                result = await asyncio.shield(task)
                break
            except asyncio.CancelledError:
                if task.done() and task.cancelled():
                    self._fail()
                    raise UnknownSqlWork("RPC task cancellation is not completion") from None
                cancelled = True
        if cancelled:
            raise asyncio.CancelledError()
        return result
    async def _request(self, operation, payload):
        if self._loop is None or self._closing or self._unknown or len(self._pending) >= 32 or self._next_id > 65536:
            raise UnknownSqlWork("RPC unavailable")
        if type(operation) is not str or type(payload) is not dict:
            raise ValueError("request shape")
        identity = self._next_id
        body = json.dumps({"version":1,"id":identity,"operation":operation,"payload":payload}, ensure_ascii=False, separators=(",", ":"), allow_nan=False).encode("utf-8", "strict")
        if not 0 < len(body) <= _MAX:
            raise ValueError("request frame budget")
        self._next_id += 1
        response = self._loop.create_future()
        self._pending[identity] = response
        write = self._loop.run_in_executor(self._writer, self._write_all, struct.pack(">I", len(body)) + body)
        self._writes.add(write)
        try:
            await asyncio.shield(write)
            return await asyncio.shield(response)
        except KnownRpcError as error:
            if error.code == "quarantined":
                self._unknown = True
            raise
        except BaseException:
            self._fail()
            raise
        finally:
            if write.done():
                self._writes.discard(write)
            # Keep every unresolved correlation on unknown; never resend it.
            if response.done() and not self._unknown:
                self._pending.pop(identity, None)
    def request_from_owned_thread(self, operation, payload):
        if self._loop is None or threading.current_thread() is self._reader:
            raise RuntimeError("wrong RPC thread")
        # Only a bootstrap-owned producer thread may use this; its actual join is
        # independently held by the supervisor. Never call from the event-loop thread.
        try:
            if asyncio.get_running_loop() is self._loop:
                raise RuntimeError("blocking RPC on event-loop thread")
        except RuntimeError as error:
            if str(error) == "blocking RPC on event-loop thread":
                raise
        return asyncio.run_coroutine_threadsafe(self.request(operation, payload), self._loop).result()
    async def close(self):
        if self._close_task is None:
            self._closing = True
            self._close_task = asyncio.create_task(self._close())
        return await self._join(self._close_task)
    async def _close(self):
        while self._writes or self._pending:
            if self._unknown:
                raise UnknownSqlWork("unknown RPC retains operation")
            await asyncio.gather(*tuple(self._writes), *tuple(self._pending.values()), return_exceptions=True)
            await asyncio.sleep(0)
        if self._loop is None:
            return
        # Close request FD after real writes/replies. Host then drains accepted SQL,
        # sends response FIN, reader reaches EOF, and BOTH local threads really join.
        await self._loop.run_in_executor(self._writer, os.close, self._write_fd)
        self._write_fd = None
        await self._read_ended.wait()
        self._reader.join()
        await self._loop.run_in_executor(self._writer, os.close, self._read_fd)
        self._read_fd = None
        self._writer.shutdown(wait=True, cancel_futures=False)
        if self._unknown:
            raise UnknownSqlWork("unknown RPC close")
