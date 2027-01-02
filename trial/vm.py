"""Drives the disk in a VM: keys, mouse and pictures from outside, commands from inside."""
import http.server, json, os, queue, shutil, socket, subprocess, sys, threading, time
from pathlib import Path
OUT = Path("pictures"); OUT.mkdir(exist_ok=True)
SIZE = (1280, 800)
todo, done = queue.Queue(), queue.Queue()
AGENT = """while :; do
  curl -s --max-time 600 http://10.0.2.2:8123/next > /tmp/next || { sleep 1; continue; }
  timeout 900 sh /tmp/next > /tmp/out 2>&1; echo "exit $?" >> /tmp/out
  curl -s --data-binary @/tmp/out http://10.0.2.2:8123/done
done
"""
class Desk(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        text = todo.get().encode()
        self.send_response(200); self.send_header("Content-Length", str(len(text))); self.end_headers(); self.wfile.write(text)
    def do_POST(self):
        text = self.rfile.read(int(self.headers["Content-Length"])).decode(errors="replace")
        self.send_response(200); self.send_header("Content-Length", "0"); self.end_headers(); done.put(text)
    def log_message(self, *_): pass
def guest(command, show=True, wait=900):
    todo.put(command); text = done.get(timeout=wait)
    if show: print(f"$ {command[:200]}\n{text[:3000]}", flush=True)
    return text
class VM:
    def __init__(self, image, home, extra=()):
        shutil.copyfile("/usr/share/OVMF/OVMF_VARS_4M.fd", "vars.fd")
        self.process = subprocess.Popen(["qemu-system-x86_64", "-machine", "q35", "-m", "9000", "-smp", "4", "-accel", "kvm", "-cpu", "host",
            "-nic", "user,model=virtio-net-pci,ipv4=on,ipv6=off", "-vga", "none", "-device", "virtio-vga,max_outputs=3,id=gpu", "-display", "none",
            "-vnc", ":1,display=gpu,head=0", "-vnc", ":2,display=gpu,head=1", "-vnc", ":3,display=gpu,head=2",
            "-device", "qemu-xhci", "-device", "usb-tablet", "-no-reboot", "-device", "intel-hda", "-device", "hda-duplex,audiodev=a", "-audiodev", "none,id=a",
            "-drive", "if=pflash,unit=0,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd", "-drive", "if=pflash,unit=1,format=raw,file=vars.fd",
            "-drive", f"if=none,id=os,format=raw,file={image},snapshot=on", "-device", "virtio-blk-pci,drive=os,bootindex=1", "-boot", "strict=on",
            "-smbios", "type=1,product=VarcoHome", "-drive", f"if=none,id=home,format=raw,file={home}", "-device", "virtio-blk-pci,drive=home,serial=varco-home",
            "-serial", "file:serial.log", "-qmp", "unix:qmp,server=on,wait=off", *extra])
        for _ in range(100):
            time.sleep(0.1)
            try: self.wire = socket.socket(socket.AF_UNIX); self.wire.connect("qmp"); break
            except OSError: pass
        self.read = self.wire.makefile("r"); self.read.readline(); self.ask("qmp_capabilities")
    def ask(self, name, **arguments):
        self.wire.sendall(json.dumps({"execute": name, "arguments": arguments}).encode() + b"\n")
        while True:
            answer = json.loads(self.read.readline())
            if "return" in answer: return answer["return"]
            if "error" in answer: print(name, answer["error"]); return None
    def keys(self, combo):
        names = {"super": "meta_l", "enter": "ret", "space": "spc", "escape": "esc", " ": "spc", ".": "dot", "-": "minus", "/": "slash", ",": "comma", ";": "semicolon", "'": "apostrophe", "=": "equal"}
        self.ask("send-key", keys=[{"type": "qcode", "data": names.get(k, k)} for k in combo.split("+")], **{"hold-time": 40}); time.sleep(0.12)
    def type(self, text):
        for c in text: self.keys({":": "shift+;", "_": "shift+-", "|": "shift+backslash", "&": "shift+7", ">": "shift+."}.get(c, "shift+" + c.lower() if c.isupper() else c))
    def move(self, x, y):
        self.ask("input-send-event", events=[{"type": "abs", "data": {"axis": "x", "value": x * 32767 // SIZE[0]}}, {"type": "abs", "data": {"axis": "y", "value": y * 32767 // SIZE[1]}}]); time.sleep(0.1)
    def click(self, x, y, button="left"):
        self.move(x, y)
        for down in (True, False): self.ask("input-send-event", events=[{"type": "btn", "data": {"button": button, "down": down}}]); time.sleep(0.08)
    def shot(self, name, after=1.5, head=0):
        time.sleep(after); self.ask("screendump", filename=str((OUT / f"{name}.png").resolve()), format="png", device="gpu", head=head); time.sleep(0.4)
def head(port, wide, high):
    """Plugs a display in, as a viewer of it that asks for a size."""
    wire = socket.create_connection(("127.0.0.1", 5900 + port)); read = wire.makefile("rb")
    read.read(12); wire.sendall(b"RFB 003.008\n"); read.read(read.read(1)[0]); wire.sendall(b"\1"); read.read(4); wire.sendall(b"\1")
    about = read.read(24); read.read(int.from_bytes(about[20:24], "big"))
    import struct
    wire.sendall(struct.pack(">BxHii", 2, 2, 0, -308))
    wire.sendall(struct.pack(">BBHHHH", 3, 0, 0, 0, 16, 16)); time.sleep(0.5)
    wire.sendall(struct.pack(">BxHHBxIHHHHI", 251, wide, high, 1, 0, 0, 0, wide, high, 0))
    threading.Thread(target=lambda: [None for _ in iter(lambda: wire.recv(65536), b"")], daemon=True).start()
    return wire
def until(what, check, seconds=300):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if check(): print("seen:", what, flush=True); return True
        time.sleep(2)
    print("NOT SEEN:", what, flush=True); return False
def windows(): return json.loads(guest("niri msg --json windows", show=False).rsplit("exit", 1)[0])
def has(app): return any(app.lower() in (w["app_id"] or "").lower() or app.lower() in (w["title"] or "").lower() for w in windows())
def start(files=None):
    Path("home").mkdir(exist_ok=True); Path("home/agent").write_text(AGENT)
    for name, text in (files or {}).items(): (p := Path("home") / name).parent.mkdir(parents=True, exist_ok=True); p.write_text(text)
    subprocess.run(["truncate", "-s", "20G", "home.img"], check=True)
    subprocess.run(["sudo", "mkfs.ext4", "-q", "-F", "-E", "root_owner=1000:1000", "-d", "home", "home.img"], check=True)
    subprocess.run(["sudo", "chmod", "666", "home.img"], check=True)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 8123), Desk); threading.Thread(target=server.serve_forever, daemon=True).start()
    vm = VM(sys.argv[1], "home.img"); time.sleep(35); vm.shot("00-desktop")
    vm.keys("super+enter"); time.sleep(4); vm.type("sh agent"); vm.keys("enter"); guest("id; uname -r; cat /proc/uptime")
    return vm
