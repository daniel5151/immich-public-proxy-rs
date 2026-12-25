"""Does Immich still wipe freshly applied tags during metadata extraction?

Usage: proxy.sh start 3901 IPP_TAG_GUARD=0, then tag_stress.py 3901 [count] [media file, default a mix]
If this never reports losses, deferred_tag_guard in src/services/tag_guard.rs may be obsolete.
"""
import sys
from concurrent.futures import ThreadPoolExecutor
from lib import RUN, Proxy, asset_tags, load_state, new_upload_album, wait_idle

P, S = Proxy(sys.argv[1]), load_state()
count = int(sys.argv[2]) if len(sys.argv) > 2 else 150
_, key = new_upload_album(S, 'Stress ' + RUN)


def upload(i):
    name = sys.argv[3] if len(sys.argv) > 3 else ('up.mp4' if i % 2 else f'up{i % 12 + 1}.jpg')
    who = f'S{i % 5} {RUN}'
    status, body, _ = P.upload(name, who, key, 's' + RUN, salt=f'{RUN}-{i}')
    if status != 200:
        sys.exit(f'upload failed: {status} {body}')
    return body['id'], who


with ThreadPoolExecutor(12) as pool:
    uploaded = dict(pool.map(upload, range(count)))
idle = wait_idle(S['admin'], ['metadataExtraction', 'sidecar'], 50)
with ThreadPoolExecutor(8) as pool:
    tags = dict(zip(uploaded, pool.map(lambda a: asset_tags(S, a), uploaded)))
lost = [a for a, who in uploaded.items() if tags[a] != ['SharedBy/' + who]]
print(f'{len(lost)} of {len(uploaded)} lost their tag' + ('' if idle else ' (WARNING: Immich was still processing)'))
