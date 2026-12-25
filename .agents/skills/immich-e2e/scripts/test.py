"""End-to-end checks through a running proxy. Usage: test.py [port]. Exits 1 on any failure."""
import io, os, sys, threading, time, urllib.request, uuid, zipfile
from concurrent.futures import ThreadPoolExecutor
from lib import E2E, IMMICH, IP, RUN, Proxy, asset_tags, http, immich, load_state, new_upload_album, wait_idle

P, S = Proxy(sys.argv[1] if len(sys.argv) > 1 else '3900'), load_state()
K, photos = S['links'], S['photos']
LOG = os.path.join(E2E, f'proxy-{P.port}.log')
log_start = os.path.getsize(LOG) if os.path.exists(LOG) else 0
failures = 0


def check(name, ok, info=''):
    global failures
    failures += not ok
    print(('PASS ' if ok else 'FAIL ') + name, '' if ok else str(info)[:400], flush=True)


# --- Viewing ---
for n in ('open', 'single', 'nometa'):
    s, j, _ = P.details(K[n])
    check(f'{n} link loads', s == 200 and not j['passwordRequired'] and j['link']['assets'], (s, j))
s, j, _ = P.details('openslug')
check('slug resolves to canonical key', s == 200 and j['link']['key'] == K['open'], (s, j))
names = {a['id']: a['uploaderName'] for a in j['link']['assets']} if s == 200 else {}
check('owner name fallback', all(names.get(p) == 'Admin' for p in photos[:5]), names)
for size in ('thumbnail', 'preview', 'fullsize', 'original'):
    s, body, h = P.req('GET', f"/share/photo/{K['open']}/{photos[0]}/{size}", raw=True)
    check('photo ' + size, s == 200 and len(body) > 100 and h['content-type'].startswith('image/'), (s, h['content-type']))
s, _, _ = P.req('GET', f'/share/photo/openslug/{photos[0]}/preview', raw=True)
check('photo via slug', s == 200, s)
s, body, _ = P.req('GET', f"/share/{K['open']}/download", raw=True)
check('zip download', s == 200 and len(zipfile.ZipFile(io.BytesIO(body)).namelist()) >= 5, s)

# --- Passwords and dead links ---
for n, k in (('key', K['pw']), ('slug', 'pwslug'), ('link the admin key cannot see', K['pwother'])):
    s, j, _ = P.details(k)
    check('password prompt: ' + n, s == 200 and j['passwordRequired'], (s, j))
for n, k in (('expired slug', 'expiredslug'), ('expired key', K['expired']), ('unknown', 'nope-nope')):
    s, j, _ = P.details(k)
    check('404: ' + n, s == 404, (s, j))
for n, pw in (('wrong', 'bad'), ('empty', '')):
    s, j, _ = P.req('POST', '/api/share/pwslug/unlock', {'password': pw})
    check(f'unlock rejects {n} password', s == 401, (s, j))
for n, k in (('slug', 'pwslug'), ('key', K['pwother'])):
    s, j, h = P.req('POST', f'/api/share/{k}/unlock', {'password': 'asd'})
    cookie = '; '.join(c.split(';')[0] for c in h.get_all('set-cookie') or [])
    s2, j2, _ = P.details(k, {'Cookie': cookie})
    check('unlock, then load by ' + n, s == 200 and s2 == 200 and not j2['passwordRequired'], (s, j, s2, j2))


# --- Uploads ---
def batch(files, key):
    """Uploads (file, uploader) pairs concurrently while following the SSE status stream."""
    session, events = uuid.uuid4().hex, {'ready': [], 'errored': []}

    def follow():
        req = urllib.request.Request(f'{P.url}/share/{key}/status/stream?session={session}', headers={'X-Real-IP': IP})
        with urllib.request.urlopen(req, timeout=130) as stream:
            event = None
            for line in stream:
                line = line.decode().strip()
                if line.startswith('event:'):
                    event = line[6:].strip()
                elif line.startswith('data:'):
                    if event == 'done':
                        return
                    if event in events:
                        events[event].append(line[5:].strip())

    thread = threading.Thread(target=follow, daemon=True)
    thread.start()
    with ThreadPoolExecutor(12) as pool:
        results = list(pool.map(lambda f: P.upload(f[0], f[1], key, session)[:2], files))
    P.req('POST', f'/share/{key}/upload/finish?session={session}', b'')
    thread.join(60)
    return results, events, not thread.is_alive()


album, key = new_upload_album(S, 'Up ' + RUN, photos[:1])
P.details(key)  # Caches /tags before the new uploaders exist: a stale list used to misattribute their photos.
people = ['Ann', 'Bob O’B', 'Çelia', 'Dee, Jr.']
files = [(f'up{n}.jpg', f'{people[n % 4]} {RUN}') for n in range(1, 12)] + [('up.mp4', 'Vid ' + RUN)]
results, events, finished = batch(files, key)
ok = all(s == 200 for s, _ in results)
check('12 concurrent uploads accepted', ok, results)
if not ok:
    sys.exit('uploads failed: skipping the checks that depend on them')
uploaded = {r['id']: f for f, (_, r) in zip(files, results)}
check('SSE reports all ready', finished and len(events['ready']) == 12 and not events['errored'], (finished, events))
names = {a['id']: a['uploaderName'] for a in P.details(key)[1]['link']['assets']}
wrong = {who: names.get(a) for a, (_, who) in uploaded.items() if names.get(a) != who}
check('attribution right after upload', not wrong, wrong)

results, events, _ = batch([('up12.jpg', 'Owner ' + RUN)], K['svcowned'])
check('upload to an album the upload account owns', results[0][0] == 200 and len(events['ready']) == 1, (results, events))

time.sleep(8)  # Past the tag guard's usual exit (2s + 4s).
check('Immich jobs drained', wait_idle(S['admin'], ['metadataExtraction', 'sidecar']))
wrong = {a: t for a, (_, who) in uploaded.items() if (t := asset_tags(S, a)) != ['SharedBy/' + who]}
check('tags survive metadata extraction', not wrong, wrong)

trashed, (name, who) = next(iter(uploaded.items()))
immich('DELETE', '/assets', {'ids': [trashed]}, S['uploader'])
results, events, _ = batch([(name, who)], key)
asset = immich('GET', '/assets/' + trashed, headers=S['uploader'])
check('re-uploading a trashed photo restores it', results[0][1]['id'] == trashed and not asset['isTrashed']
      and asset_tags(S, trashed) == ['SharedBy/' + who] and len(events['ready']) == 1, (results, asset['isTrashed'], events))

# The proxy asks for 1000 per page, so page through the same query directly with a small size.
parent = next(t['id'] for t in immich('GET', '/tags', headers=S['uploader']) if t['value'] == 'SharedBy')
seen, pages, cursor = [], 0, None
while pages == 0 or cursor:
    query = {'filter': {'albumIds': {'any': [album]}, 'tagIds': {'any': [parent]}}, 'size': 5}
    if cursor:
        query['cursor'] = cursor
    s, j, _ = http('POST', IMMICH + '/search/metadata', query, {'x-api-key': S['upload_key']})
    if s != 200:
        break
    seen += [a['id'] for a in j['assets']['items']]
    pages, cursor = pages + 1, j['assets']['nextCursor']
check('search cursor has no gaps or repeats', s == 200 and sorted(seen) == sorted(uploaded), (s, pages, len(seen)))

# --- Proxy log: many upstream failures are survivable, so they only show up here ---
if os.path.exists(LOG):
    with open(LOG) as f:
        f.seek(log_start)
        noisy = [l.strip() for l in f if ' WARN ' in l or ' ERROR ' in l]
    # The admin key can't share an album owned by the upload account. The upload works regardless.
    unexpected = [l for l in noisy if not (S['svc_album'] in l and 'album.share' in l)]
    check('no unexpected warnings in the proxy log', not unexpected, '\n  '.join([''] + unexpected[:5]))
print('ALL PASSED' if not failures else f'{failures} FAILED')
sys.exit(bool(failures))
