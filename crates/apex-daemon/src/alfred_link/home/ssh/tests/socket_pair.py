"""Isolated SSH transport for the optional Rust/Swift home sign-in test.

The only SSH operation is a single exec on each Unix socket pair. There is
no shell. The authenticated server callback attaches to the Rust test over
its parent pipes, while the Swift fixture receives only SSH stream data.
"""
import asyncio
import hashlib
import json
import socket
import sys

import asyncssh


USER = "alfred-fixture"


async def main():
    host = asyncssh.generate_private_key("ssh-ed25519")
    client = asyncssh.generate_private_key("ssh-ed25519")

    class Server(asyncssh.SSHServer):
        def public_key_auth_supported(self):
            return True

        def validate_public_key(self, username, key):
            return username == USER and key.public_data == client.public_data

    async def from_rust():
        line = await asyncio.to_thread(sys.stdin.buffer.readline, 16385)
        assert line.endswith(b"\n") and len(line) <= 16384
        return line

    def to_rust(line):
        sys.stdout.buffer.write(line)
        sys.stdout.buffer.flush()

    phone = await asyncio.create_subprocess_exec(
        sys.argv[1], "--ssh", stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE
    )
    try:
        pin = list(hashlib.sha256(host.public_data).digest())
        identity = json.loads(await phone.stdout.readline())
        to_rust(json.dumps([identity, pin]).encode() + b"\n")
        phone.stdin.write(await from_rust())
        command = json.loads(await phone.stdout.readline())

        for requests in (2, 1):
            async def attach(process):
                session = process.channel.get_connection()
                callback = dict(principal=process.get_extra_info("username"),
                                host_key=list(session.get_server_host_key().public_data),
                                command=process.command)
                to_rust(json.dumps(callback).encode() + b"\n")
                for _ in range(requests):
                    process.stdout.write(await from_rust())
                    to_rust(await process.stdin.readline())
                process.stdout.write(await from_rust())
                process.exit(0)

            a, b = socket.socketpair()
            server, conn = await asyncio.gather(
                asyncssh.run_server(a, config=None, server_factory=Server,
                                    server_host_keys=[host], process_factory=attach, encoding=None),
                asyncssh.connect("fixture.invalid", sock=b, config=None, username=USER,
                                 known_hosts=([host.convert_to_public()], [], []),
                                 client_keys=[client], agent_path=None, encoding=None),
            )
            try:
                assert conn.get_server_host_key().public_data == host.public_data
                process = await conn.create_process(command)
                for _ in range(requests):
                    phone.stdin.write(await process.stdout.readline())
                    process.stdin.write(await phone.stdout.readline())
                phone.stdin.write(await process.stdout.readline())
                await process.wait(check=True)
            finally:
                conn.close()
                server.close()
                await asyncio.gather(conn.wait_closed(), server.wait_closed())
        phone.stdin.close()
        assert await phone.wait() == 0
    finally:
        if phone.returncode is None:
            phone.kill()
            await phone.wait()


asyncio.run(asyncio.wait_for(main(), 25))
