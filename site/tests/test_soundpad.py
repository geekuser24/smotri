import hashlib
import json
import os
from pathlib import Path
import tempfile
import unittest
import zipfile
from unittest.mock import patch

from fastapi.testclient import TestClient
import httpx
import server
import soundpad


class SoundPadTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        base = Path(tmp.name)
        self.source = base / 'source'
        self.source.mkdir()
        self.store = base / 'published'
        root_patch = patch.object(soundpad, 'ROOT', self.store)
        root_patch.start()
        self.addCleanup(root_patch.stop)
        self.client = TestClient(server.app, base_url='https://smotri.cc')
        self.addCleanup(self.client.close)
        self.uri = '/api/soundpad/'
        self.token = 'test-fixture-only'
        env = patch.dict(os.environ, {'MYINSTANTS_API_TOKEN': self.token})
        env.start()
        self.addCleanup(env.stop)
        soundpad.recent.clear()
        self.addCleanup(soundpad.recent.clear)

    def publish(self):
        return soundpad.build_index(self.source, self.store, 'Fixture')

    def test_language_alias_keeps_title_and_credit(self):
        originals = self.store.parent / 'CC0'
        originals.mkdir()
        (originals / 'whoosh.wav').write_bytes(b'RIFF0000WAVE' + bytes(8))
        (self.source / 'keyboard.mp3').write_bytes(b'ID3fixture')
        self.assertEqual(soundpad.build_index(self.source, self.store, 'Bank', originals=originals), 2)
        for word, title, credit in [('вжух', 'whoosh', 'Smotri Sounds · CC0'), ('клавиатура', 'keyboard', 'Bank')]:
            found = self.client.get(self.uri + 'smotri', params={'name': word}).json()['results']
            self.assertEqual([(i['title'], i['credit']) for i in found], [(title, credit)])

    def test_search_and_file(self):
        (self.source / 'Стекло').mkdir()
        data = b'RIFF0000WAVE' + bytes(400000)
        (self.source / 'Стекло' / 'Hit_1.WAV').write_bytes(data)
        (self.source / 'other.mp3').write_bytes(b'ID3other')
        (self.source / 'extra.m4a').write_bytes(b'0000ftyp1234')
        (self.source / '.hidden').mkdir()
        (self.source / '.hidden' / 'private.wav').write_bytes(b'invalid')
        (self.source / '.hidden.wav').write_bytes(b'invalid')
        (self.source / 'unknown.png').write_bytes(b'invalid')
        (self.source / 'link.wav').symlink_to(self.source / '.hidden.wav')
        (self.source / 'folder').symlink_to(self.source, target_is_directory=True)
        self.assertEqual(self.publish(), 3)
        response = self.client.get(self.uri + 'smotri', params={'name': 'стекло hiT'})
        self.assertEqual(response.status_code, 200)
        digest = hashlib.sha256(data).hexdigest()
        url = soundpad.BASE + digest + '.wav'
        self.assertEqual(response.json(), {'results': [{'title': 'Стекло / Hit_1', 'id': digest,
                         'url': url, 'credit': 'Fixture'}], 'next': False})
        audio = self.client.get(url)
        self.assertEqual(audio.content, data)
        self.assertEqual(int(audio.headers['content-length']), len(data))
        self.assertEqual(audio.headers['content-type'], 'audio/wav')
        self.assertEqual(self.client.get(url[:-3] + 'mp3').status_code, 404)
        self.assertEqual(self.client.get(self.uri + 'audio/catalog.json').status_code, 404)
        self.assertEqual(self.client.get(self.uri + 'audio/..%2fconfig.json').status_code, 404)
        location = self.store / 'audio' / (digest + '.wav')
        location.unlink()
        location.symlink_to(self.source / '.hidden.wav')
        self.assertEqual(self.client.get(url).status_code, 404)
        location.unlink()
        location.write_bytes(b'')
        self.assertEqual(self.client.get(url).status_code, 404)

    def test_zip_plus_extras_with_hash_allowlist(self):
        path = self.store.parent / 'owner.zip'
        data = b'RIFF0000WAVE' + bytes(400000)
        extra = b'ID3other'
        (self.source / 'other.mp3').write_bytes(extra)
        (self.source / 'unapproved.mp3').write_bytes(b'ID3other_private')
        with zipfile.ZipFile(path, 'w', compression=zipfile.ZIP_DEFLATED) as z:
            z.writestr('folder/Glass.wav', data)
            z.writestr('folder/hidden.mp3', b'ID3private')
            z.writestr('.meta/test.mp3', b'not audio')
            z.writestr('/absolute.mp3', b'not audio')
            z.writestr('../private.mp3', b'not audio')
            z.writestr('rom/movie.mp4', b'not audio')
            z.writestr('__MACOSX/other.wav', b'not audio')
            symlink = zipfile.ZipInfo('link.mp3')
            symlink.external_attr = 0o120777 << 16
            z.writestr(symlink, b'/etc/passwd')
        approved = {hashlib.sha256(raw).hexdigest() for raw in (data, extra)}
        allow = self.store.parent / 'approved.txt'
        allow.write_text('\n'.join(approved))
        self.assertEqual(soundpad.approved_hashes(allow), approved)
        count = soundpad.build_index(self.source, self.store, 'Fixture', path, approved)
        self.assertEqual(count, 2)
        self.assertEqual(len(list((self.store / 'audio').iterdir())), 1)
        files = self.client.get(self.uri + 'smotri').json()['results']
        self.assertEqual({row['id'] for row in files}, approved)
        url = next(row['url'] for row in files if row['url'].endswith('.wav'))
        os.environ['SMOTRI_SOUNDS_ZIP'] = ''
        self.assertEqual(self.client.get(url).status_code, 404)
        os.environ['SMOTRI_SOUNDS_ZIP'] = str(path)
        for _ in range(5):
            self.assertEqual(self.client.get(url).content, data)
        # Replacing the authorized archive must never expose unrelated content.
        with zipfile.ZipFile(path, 'w') as z:
            z.writestr('folder/Glass.wav', b'RIFF0000WAVEprivate')
        self.assertEqual(self.client.get(url).status_code, 404)
        with self.assertRaisesRegex(ValueError, 'Missing approved'):
            soundpad.build_index(self.source, self.store, 'Fixture', path, approved)
        with zipfile.ZipFile(path, 'w') as z:
            z.writestr('folder/Glass.wav', b'<html>')
        self.assertEqual(self.client.get(url).status_code, 404)
        path.write_bytes(b'corrupt')
        self.assertEqual(self.client.get(url).status_code, 404)

    def test_pagination_and_atomic_refresh(self):
        search = self.uri + 'smotri'
        self.assertEqual(self.client.get(search).status_code, 503)
        for i in range(soundpad.PAGE_SIZE + 1):
            (self.source / f'{i:02}.mp3').write_bytes(b'ID3' + bytes([i]))
        self.publish()
        page = self.client.get(search).json()
        self.assertTrue(page['next'])
        self.assertEqual(len(page['results']), soundpad.PAGE_SIZE)
        last = self.client.get(search + '?page=2').json()
        self.assertFalse(last['next'])
        self.assertEqual(len(last['results']), 1)
        removed = page['results'][0]['url']
        (self.source / '00.mp3').unlink()
        (self.source / 'incorrect.wav').write_bytes(b'html')
        with self.assertRaises(ValueError):
            self.publish()
        self.assertEqual(self.client.get(search).json(), page)
        (self.source / 'incorrect.wav').unlink()
        self.publish()
        self.assertFalse(self.client.get(search).json()['next'])
        self.assertEqual(self.client.get(removed).status_code, 404)
        for suffix in ('?name=' + 'a' * 101, '?page=0', '?page=1001', '?name=%00'):
            self.assertIn(self.client.get(search + suffix).status_code, (400, 422))

    def test_corrupt_index_and_oversize(self):
        self.store.mkdir()
        index = self.store / 'catalog.json'
        index.write_text(json.dumps([{'id': '../evil', 'title': 'x', 'ext': 'mp3', 'credit': 'y'}]))
        self.assertEqual(self.client.get(self.uri + 'smotri').status_code, 503)
        index.write_text('[' * 5000)
        self.assertEqual(self.client.get(self.uri + 'smotri').status_code, 503)
        with (self.source / 'big.mp3').open('wb') as out:
            out.truncate(soundpad.MAX_BYTES + 1)
        with self.assertRaisesRegex(ValueError, '64 MiB'):
            self.publish()
        with self.assertRaises(ValueError):
            soundpad.build_index(self.source, self.source / 'audio', 'Fixture')

    def test_relay_disabled_without_key_and_hostile_queries(self):
        with patch.object(soundpad, 'fetch_instants') as fetch:
            os.environ['MYINSTANTS_API_TOKEN'] = ''
            relay = self.uri + 'myinstants'
            self.assertEqual(self.client.get(relay + '?name=pop').status_code, 503)
            for suffix in ('', '?name=', '?name=%00', '?name=a&page=0', '?name=a&page=1001'):
                self.assertIn(self.client.get(relay + suffix).status_code, (400, 422))
            fetch.assert_not_called()

    def test_relay_only_forwards_valid_rows_and_enforces_limits(self):
        relay = self.uri + 'myinstants'
        sound = {'slug': 'pop', 'name': 'Pop', 'sound': 'https://www.myinstants.com/media/sounds/pop.mp3'}
        rows = [dict(sound, user={'username': 'Creator'}), None, dict(sound, slug='../secret'),
                dict(sound, sound='https://evil.invalid/pop.mp3'),
                dict(sound, sound='https://www.myinstants.com/media/sounds/..%2fsecret.mp3')]
        payload = {'results': rows, 'next': 'private'}
        with patch.object(soundpad, 'fetch_instants', return_value=soundpad.relay_results(payload)) as fetch:
            r = self.client.get(relay + '?name=pop')
            self.assertEqual(r.json(), {'results': [dict(sound, credit='Creator')], 'next': 'yes'})
            self.assertNotIn(self.token, r.text)
            self.assertIn('no-store', r.headers['Cache-Control'])
            self.assertEqual(self.client.get(relay + '?name=pop').status_code, 429)
            fetch.assert_awaited_once_with('pop', 1, self.token)
        soundpad.recent.clear()
        for i in range(100):
            soundpad.reserve_request(str(i))
        self.assertEqual(self.client.get(relay + '?name=pop').status_code, 429)

    def test_relay_provider_errors(self):
        with patch.object(soundpad, 'fetch_instants', side_effect=httpx.ConnectError(self.token)):
            r = self.client.get(self.uri + 'myinstants?name=pop')
            self.assertEqual(r.status_code, 502)
            self.assertNotIn(self.token, r.text)


if __name__ == '__main__':
    unittest.main()
