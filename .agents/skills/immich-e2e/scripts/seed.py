"""Creates accounts, API keys, albums and share links in the empty test Immich (run by up.sh)."""
import json, os, subprocess
from lib import E2E, IMMICH, immich, wait_idle

# Keep in sync with "API Key Permissions" in README.md, so the tests also verify that list.
ADMIN_PERMISSIONS = ['tag.read', 'asset.read', 'user.read', 'albumUser.create']
UPLOAD_PERMISSIONS = ['asset.upload', 'tag.create', 'tag.read', 'tag.asset', 'albumAsset.create',
                      'asset.delete', 'asset.read', 'asset.view', 'user.read']


def login(email, password):
    return {'Authorization': 'Bearer ' + immich('POST', '/auth/login', {'email': email, 'password': password})['accessToken']}


immich('POST', '/auth/admin-sign-up', {'email': 'admin@e2e.test', 'name': 'Admin', 'password': 'pw-admin'})
admin = login('admin@e2e.test', 'pw-admin')
immich('POST', '/admin/users', {'email': 'up@e2e.test', 'name': 'Uploader Svc', 'password': 'pw-up'}, admin)
uploader = login('up@e2e.test', 'pw-up')
admin_key = immich('POST', '/api-keys', {'name': 'ipp', 'permissions': ADMIN_PERMISSIONS}, admin)['secret']
upload_key = immich('POST', '/api-keys', {'name': 'ipp-up', 'permissions': UPLOAD_PERMISSIONS}, uploader)['secret']

photos = []
for i in range(1, 7):
    out = subprocess.run(['curl', '-s', IMMICH + '/assets', '-H', 'Authorization: ' + admin['Authorization'],
                          '-F', f'assetData=@{E2E}/media/own{i}.jpg', '-F', f'fileCreatedAt=2026-01-0{i}T10:00:00.000Z',
                          '-F', f'fileModifiedAt=2026-01-0{i}T10:00:00.000Z'], capture_output=True, text=True).stdout
    photos.append(json.loads(out)['id'])

album = immich('POST', '/albums', {'albumName': 'E2E Album', 'assetIds': photos[:5]}, admin)['id']
svc_album = immich('POST', '/albums', {'albumName': 'Uploader-owned'}, uploader)['id']


def link(owner, **fields):
    return immich('POST', '/shared-links', fields, owner)['key']


links = {
    'open': link(admin, type='ALBUM', albumId=album, allowUpload=True, slug='openslug'),
    'pw': link(admin, type='ALBUM', albumId=album, password='asd', slug='pwslug'),
    'expired': link(admin, type='ALBUM', albumId=album, slug='expiredslug', expiresAt='2026-01-01T00:00:00.000Z'),
    'nometa': link(admin, type='ALBUM', albumId=album, showMetadata=False),
    'single': link(admin, type='INDIVIDUAL', assetIds=[photos[5]]),
    # Owned by the upload account, so the admin key can neither see nor share these.
    'svcowned': link(uploader, type='ALBUM', albumId=svc_album, allowUpload=True),
    'pwother': link(uploader, type='ALBUM', albumId=svc_album, password='asd'),
}
wait_idle(admin, ['metadataExtraction', 'thumbnailGeneration'])
with open(os.path.join(E2E, 'state.json'), 'w') as f:
    json.dump({'admin_key': admin_key, 'upload_key': upload_key, 'admin': admin, 'uploader': uploader,
               'album': album, 'svc_album': svc_album, 'photos': photos, 'links': links}, f, indent=1)
print('seeded links:', ', '.join(links))
