"""Shared helpers for seed.py, test.py and tag_stress.py. Standard library only."""
import io, json, os, random, subprocess, sys, time, urllib.error, urllib.parse, urllib.request, uuid

E2E = os.environ.get('E2E_DIR') or os.path.join(subprocess.check_output(
    ['git', '-C', os.path.dirname(os.path.abspath(__file__)), 'rev-parse', '--show-toplevel'], text=True).strip(), 'target/e2e')
IMMICH = 'http://127.0.0.1:22830/api'
RUN = uuid.uuid4().hex[:5]
# The proxy runs with IPP_TRUST_PROXY=1, so a fresh IP per run avoids tripping its rate limits on reruns.
IP = '10.%d.%d.%d' % tuple(random.randrange(1, 255) for _ in range(3))


def load_state():
    path = os.path.join(E2E, 'state.json')
    if not os.path.exists(path):
        sys.exit('no state.json: run scripts/up.sh first')
    return json.load(open(path))


def http(method, url, body=None, headers=None, raw=False):
    """Returns (status, parsed JSON or bytes, headers). Never raises on HTTP errors."""
    data = body if isinstance(body, (bytes, type(None))) else json.dumps(body).encode()
    headers = dict(headers or {})
    if body is not None:
        headers.setdefault('Content-Type', 'application/json')
    try:
        res = urllib.request.urlopen(urllib.request.Request(url, method=method, data=data, headers=headers), timeout=60)
    except urllib.error.HTTPError as e:
        res = e
    out = res.read()
    if not raw:
        try:
            out = json.loads(out)
        except ValueError:
            pass
    return res.status, out, res.headers


def immich(method, path, body=None, headers=None):
    """Calls Immich directly, exiting on any error status."""
    status, out, _ = http(method, IMMICH + path, body, headers)
    if status >= 300:
        sys.exit(f'{method} {path} -> {status}: {out}')
    return out


class Proxy:
    def __init__(self, port):
        self.port, self.url = port, f'http://127.0.0.1:{port}'

    def req(self, method, path, body=None, headers=None, raw=False):
        return http(method, self.url + path, body, {'Origin': self.url, 'X-Real-IP': IP, **(headers or {})}, raw)

    def details(self, key, headers=None):
        return self.req('GET', '/api/share/' + key, headers=headers)

    def upload(self, name, uploader, key, session, salt=RUN):
        """Sends the same multipart fields as frontend/src/hooks/useUpload.ts."""
        content = open(os.path.join(E2E, 'media', name), 'rb').read() + unique_suffix(name, salt)
        bd, out = uuid.uuid4().hex, io.BytesIO()
        for field in ('fileCreatedAt', 'fileModifiedAt'):
            out.write(f'--{bd}\r\nContent-Disposition: form-data; name="{field}"\r\n\r\n2026-02-01T10:00:00.000Z\r\n'.encode())
        out.write(f'--{bd}\r\nContent-Disposition: form-data; name="assetData"; filename="{name}"\r\n'
                  'Content-Type: application/octet-stream\r\n\r\n'.encode() + content + f'\r\n--{bd}--\r\n'.encode())
        return self.req('POST', f'/share/{key}/upload?session={session}', out.getvalue(),
                        {'Content-Type': f'multipart/form-data; boundary={bd}', 'x-uploader-name': urllib.parse.quote(uploader)})


def unique_suffix(name, salt):
    """Changes the checksum but keeps the file valid (trailing bytes in a JPEG, a `free` box in an MP4)."""
    salt = salt.encode()
    return (len(salt) + 8).to_bytes(4, 'big') + b'free' + salt if name.endswith('mp4') else salt


def wait_idle(admin, queues, timeout=45):
    """Waits for Immich job queues to drain. Ignore others: `notifications` always holds delayed jobs."""
    end = time.time() + timeout
    while time.time() < end:
        stats = {q['name']: q['statistics'] for q in immich('GET', '/queues', headers=admin)}
        if not any(stats[q][k] for q in queues for k in ('active', 'waiting')):
            return True
        time.sleep(0.5)
    return False


def asset_tags(state, asset_id):
    return [t['value'] for t in immich('GET', '/assets/' + asset_id, headers=state['uploader']).get('tags') or []]


def new_upload_album(state, name, asset_ids=()):
    """A new album the upload account isn't a member of yet. Returns (album id, share key)."""
    album = immich('POST', '/albums', {'albumName': name, 'assetIds': list(asset_ids)}, state['admin'])['id']
    link = immich('POST', '/shared-links', {'type': 'ALBUM', 'albumId': album, 'allowUpload': True}, state['admin'])
    return album, link['key']
