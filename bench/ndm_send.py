"""Hand a URL to Neat Download Manager the way its browser extension does
(WebSocket ws://127.0.0.1:10007/download, protocol "neatextension.v1"). Bench use only."""

import base64
import os
import socket
import sys


def send(url: str, size: int, ctype: str = "application/octet-stream") -> None:
    msg = f"1:GET\r\n2:{url}\r\n6:normal\r\nContent-Length: 0\r\n8:{ctype}\r\n7:{size}\r\n".encode()
    s = socket.create_connection(("127.0.0.1", 10007), timeout=5)
    key = base64.b64encode(os.urandom(16)).decode()
    s.sendall((f"GET /download HTTP/1.1\r\nHost: 127.0.0.1:10007\r\nUpgrade: websocket\r\n"
               f"Connection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n"
               f"Sec-WebSocket-Protocol: neatextension.v1\r\n\r\n").encode())
    reply = s.recv(4096)
    assert b" 101 " in reply, reply[:200]
    mask = os.urandom(4)
    n = len(msg)
    header = bytes([0x81]) + (bytes([0x80 | n]) if n < 126 else bytes([0x80 | 126]) + n.to_bytes(2, "big"))
    s.sendall(header + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(msg)))
    s.close()


if __name__ == "__main__":
    send(sys.argv[1], int(sys.argv[2]))
