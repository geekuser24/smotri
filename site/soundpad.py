"""Smotri Sounds public store and independent, opt-in MyInstants search.

Run this module as a CLI only on a curated directory cleared for redistribution.
Only the owner can explicitly approve ZIP members. There is no pack API.
"""
import argparse
import asyncio
from collections import deque
from contextlib import contextmanager, ExitStack
from functools import lru_cache
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import re
import stat
import tempfile
import threading
import time
import unicodedata
import zipfile
import zlib

import httpx
from fastapi import APIRouter, HTTPException, Query, Request
from fastapi.responses import StreamingResponse
from starlette.background import BackgroundTask

router = APIRouter(prefix='/api/soundpad')
ROOT = Path(os.environ.get('SMOTRI_SOUNDS_ROOT', '/var/lib/smotri/sounds'))
BASE = 'https://smotri.cc/api/soundpad/audio/'
FORMATS = {'wav': 'audio/wav', 'mp3': 'audio/mpeg', 'm4a': 'audio/mp4'}
MAX_BYTES = 64 * 1024 * 1024
MAX_INDEX = 8 * 1024 * 1024
MAX_FILES = 10000
PAGE_SIZE = 30
INDEX_LOCK = threading.Lock()
MAX_ZIP = 4 * 1024**3
ZIP_ERRORS = (OSError, ValueError, EOFError, RuntimeError, zipfile.BadZipFile, zlib.error)
ZIP_LIMIT = threading.BoundedSemaphore(4)


def clean(value, size):
    if not isinstance(value, str) or not 1 <= len(value) <= size or not value.isprintable():
        raise ValueError('Invalid text')
    return value


def normalize(text):
    return ' '.join(re.findall(r'[^\W_]+', unicodedata.normalize('NFKC', text).casefold()))


# Keep titles as provided by the author. Russian and English keywords also
# match common SFX Bank folder names, including compound searches.
ALIASES = {
    'whoosh': 'свист вжух пролёт пролет взмах', 'slicers': 'срез нарезка взмах',
    'hits': 'удар удары импакт', 'punch': 'удар кулак', 'impact': 'удар импакт',
    'camera': 'камера фотоаппарат', 'shutter': 'затвор', 'keyboard': 'клавиатура клавиши печать',
    'cash': 'деньги касса монеты', 'glass': 'стекло', 'paper': 'бумага лист',
    'glitch': 'глитч помехи', 'noise': 'шум', 'flash': 'вспышка', 'fire': 'огонь',
    'burn': 'огонь горение', 'lighter': 'зажигалка', 'atmosphere': 'атмосфера фон',
    'pencil': 'карандаш', 'marker': 'маркер', 'rise': 'нарастание райзер',
    'phone': 'телефон звонок', 'sms': 'смс уведомление', 'radio': 'радио',
    'gun': 'выстрел оружие', 'zoom': 'зум приближение', 'vinyl': 'винил пластинка',
    'vhs': 'кассета пленка плёнка', 'pop': 'поп хлопок', 'slide': 'слайд переход',
    'slow motion': 'замедление слоумо', 'crackle': 'треск', 'clothes': 'одежда',
    'spin': 'вращение', 'projector': 'проектор', 'sizzle': 'шипение',
}


def searchable(title, credit):
    text = normalize(title)
    related = ' '.join(tags for word, tags in ALIASES.items() if word in text)
    return ' '.join((text, normalize(credit), related))


def valid_name(value, empty=False):
    if (value or not empty) and (not value.isprintable() or not value.strip()):
        raise HTTPException(400, 'Invalid search')
    return value.strip()


def regular(fd, limit):
    meta = os.fstat(fd)
    if not stat.S_ISREG(meta.st_mode) or meta.st_nlink != 1 or not 0 < meta.st_size <= limit:
        raise ValueError('Expected a regular, nonempty file within the size limit')
    return meta.st_size


@lru_cache(maxsize=1)
def read_index(path, revision):
    with path.open('rb') as index:
        regular(index.fileno(), MAX_INDEX)
        raw = index.read(MAX_INDEX + 1)
    if len(raw) > MAX_INDEX:
        raise ValueError('Index too large')
    rows = json.loads(raw)
    if not isinstance(rows, list) or not 1 <= len(rows) <= MAX_FILES:
        raise ValueError('Invalid catalog')
    catalog = {}
    for entry in rows:
        if not isinstance(entry, dict):
            raise ValueError('Invalid sound')
        key = clean(entry['id'], 64)
        ext = clean(entry['ext'], 3)
        if not re.fullmatch('[a-f0-9]{64}', key) or ext not in FORMATS:
            raise ValueError('Invalid file reference')
        title = clean(entry['title'], 200)
        credit = clean(entry['credit'], 160)
        filename = f'{key}.{ext}'
        member = entry.get('member')
        if member is not None and (type(member) is not int or not 0 <= member < MAX_FILES):
            raise ValueError('Invalid member')
        catalog[filename] = (searchable(title, credit), dict(id=key, title=title, url=BASE + filename, credit=credit), member)
    return catalog


def current_index():
    try:
        index = ROOT / 'catalog.json'
        meta = index.lstat()
        if not stat.S_ISREG(meta.st_mode) or ROOT.is_symlink():
            raise ValueError('Invalid catalog')
        with INDEX_LOCK:
            return read_index(index, (meta.st_ino, meta.st_mtime_ns, meta.st_size))
    except (OSError, ValueError, KeyError, RecursionError):
        raise HTTPException(503, 'Sound library unavailable') from None


@router.get('/smotri')
def search(name: str = Query('', max_length=100), page: int = Query(1, ge=1, le=1000)):
    name = valid_name(name, empty=True)
    words = normalize(name).split()
    if name and not words:
        return {'results': [], 'next': False}
    start = (page - 1) * PAGE_SIZE
    matches = [row for title, row, _ in current_index().values() if all(token in title for token in words)]
    return {'results': matches[start:start + PAGE_SIZE], 'next': len(matches) > start + PAGE_SIZE}


def archive_info(item):
    path = PurePosixPath(item.filename)
    ext = path.suffix.lower().lstrip('.')
    if (item.is_dir() or ext not in ('wav', 'mp3') or path.is_absolute()
            or item.filename != item.orig_filename or '\\' in item.filename
            or len(path.parts) > 24 or any(part.startswith('.') or part == '__MACOSX' for part in path.parts)
            or stat.S_IFMT(item.external_attr >> 16) not in (0, stat.S_IFREG)):
        return None
    if (item.flag_bits & 1 or item.compress_type not in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED)
            or not 0 < item.file_size <= MAX_BYTES or not 0 < item.compress_size <= MAX_BYTES + 1024**2):
        raise ValueError('Unsupported or oversized ZIP sound')
    parts = path.with_suffix('').parts
    if len(parts) > 1 and parts[0].lower().endswith('.mp4'):
        parts = parts[1:]
    return ext, clean(' / '.join(parts), 200)


class ArchiveReader(io.BufferedReader):
    # Reject implausibly large central directory reads before zipfile allocates.
    def read(self, size=-1):
        if size < 0:
            size = os.fstat(self.fileno()).st_size - self.tell()
        if not 0 <= size <= MAX_INDEX:
            raise ValueError('ZIP directory too large')
        return super().read(size)


@contextmanager
def archive(path):
    if not path.is_absolute() or path.suffix.lower() != '.zip':
        raise ValueError('An absolute ZIP path is required')
    with ArchiveReader(io.FileIO(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), 'rb')) as f:
        regular(f.fileno(), MAX_ZIP)
        with zipfile.ZipFile(f) as z:
            if len(z.infolist()) > MAX_FILES:
                raise ValueError('Too many ZIP members')
            yield z


def open_member(stack, filename, number):
    # Only the operator's configured archive can be opened. No filename or
    # filesystem path comes from the manifest, and ZIP contents stay in memory.
    z = stack.enter_context(archive(Path(os.environ.get('SMOTRI_SOUNDS_ZIP', ''))))
    entries = z.infolist()
    if number >= len(entries):
        raise ValueError('Missing member')
    item = entries[number]
    info = archive_info(item)
    key, ext = filename.rsplit('.', 1)
    if not info or info[0] != ext:
        raise ValueError('Invalid member')
    # Check digest before streaming, so replacing an archive or editing the
    # index cannot inadvertently serve a different, unapproved sound.
    with z.open(item) as src:
        if hash_audio(src, item.file_size, ext) != key:
            raise ValueError('Archive changed')
    return stack.enter_context(z.open(item)), item.file_size


def open_audio(filename):
    # The catalog contains only hash-derived file names. Open relative to a
    # directory descriptor, without following a swapped file or directory link.
    directory = os.open(ROOT / 'audio', os.O_DIRECTORY | os.O_RDONLY | os.O_NOFOLLOW)
    try:
        fd = os.open(filename, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=directory)
        try:
            size = regular(fd, MAX_BYTES)
        except (OSError, ValueError):
            os.close(fd)
            raise
        return os.fdopen(fd, 'rb'), size
    finally:
        os.close(directory)


@router.get('/audio/{filename}')
def audio(filename: str):
    entry = current_index().get(filename)
    if entry is None:
        raise HTTPException(404, 'Sound not found')
    with ExitStack() as stack:
        try:
            if entry[2] is None:
                stream, size = open_audio(filename)
                stack.callback(stream.close)
            else:
                if not ZIP_LIMIT.acquire(blocking=False):
                    raise HTTPException(503, 'Sound library busy')
                try:
                    stream, size = open_member(stack, filename, entry[2])
                finally:
                    ZIP_LIMIT.release()
        except ZIP_ERRORS:
            raise HTTPException(404, 'Sound not found') from None
        lifetime = stack.pop_all()

    def chunks():
        with lifetime:
            left = size
            while left:
                chunk = stream.read(min(left, 128 * 1024))
                if not chunk:
                    break
                left -= len(chunk)
                yield chunk

    return StreamingResponse(chunks(), media_type=FORMATS[filename.rsplit('.', 1)[1]],
                             headers={'Content-Length': str(size)}, background=BackgroundTask(lifetime.close))


# One worker, as configured in smotri.service. Keep only the last hour's
# timestamps and client identities. Never store queries, audio or results.
recent = deque(maxlen=100)


def reserve_request(address):
    now = time.monotonic()
    while recent and now - recent[0][0] >= 3600:
        recent.popleft()
    if len(recent) >= 100 or any(ip == address and now - start < 7 for start, ip in recent):
        raise HTTPException(429, 'MyInstants search limit')
    recent.append((now, address))


def relay_results(data):
    if not isinstance(data, dict) or not isinstance(data.get('results'), list):
        raise ValueError('Invalid response')
    results = []
    for row in data['results'][:50]:
        if not isinstance(row, dict):
            continue
        try:
            slug = clean(row.get('slug'), 200)
            name = clean(row.get('name'), 200)
            sound = clean(row.get('sound'), 2048)
            user = row.get('user') or row.get('username') or row.get('author')
            if isinstance(user, dict):
                user = user.get('username')
            credit = clean(user or 'MyInstants', 160)
        except ValueError:
            continue
        if not re.fullmatch('[A-Za-z0-9_-]+', slug):
            continue
        if not re.fullmatch(r'https://www\.myinstants\.com/media/sounds/[^/?#\\]+\.mp3', sound):
            continue
        if re.search(r'%(?:2f|5c|00|25)', sound, re.I):
            continue
        results.append(dict(slug=slug, name=name, sound=sound, credit=credit))
    # Do not forward arbitrary pagination URLs or metadata to clients.
    return {'results': results, 'next': 'yes' if data.get('next') else None}


async def fetch_instants(name, page, token):
    async with httpx.AsyncClient(timeout=8, follow_redirects=False, trust_env=False) as client:
        async with client.stream(
            'GET', 'https://www.myinstants.com/api/v1/instants/',
            params={'name': name, 'page': page, 'format': 'json'},
            headers={'Authorization': 'Token ' + token, 'Accept-Encoding': 'identity'},
        ) as response:
            if response.status_code == 429:
                raise HTTPException(429, 'MyInstants search limit')
            if response.status_code != 200 or response.headers.get('Content-Encoding', 'identity') != 'identity':
                raise ValueError('Provider unavailable')
            body = bytearray()
            async for chunk in response.aiter_raw():
                if len(body) + len(chunk) > 1024 * 1024:
                    raise ValueError('Response too large')
                body.extend(chunk)
            return relay_results(json.loads(body))


@router.get('/myinstants')
async def myinstants(request: Request, name: str = Query(..., min_length=1, max_length=100),
                    page: int = Query(1, ge=1, le=1000)):
    name = valid_name(name)
    token = os.environ.get('MYINSTANTS_API_TOKEN', '')
    if not re.fullmatch('[A-Za-z0-9_-]{16,256}', token):
        raise HTTPException(503, 'MyInstants integration not configured')
    reserve_request(request.client.host if request.client else '')
    try:
        return await asyncio.wait_for(fetch_instants(name, page, token), timeout=12)
    except (asyncio.TimeoutError, httpx.HTTPError, ValueError, RecursionError):
        raise HTTPException(502, 'MyInstants unavailable') from None


@contextmanager
def atomic_file(directory):
    with tempfile.NamedTemporaryFile(dir=directory, delete=False) as tmp:
        path = Path(tmp.name)
        try:
            yield tmp
        finally:
            path.unlink(missing_ok=True)


def hash_audio(src, size, ext, out=None):
    digest = hashlib.sha256()
    first = True
    while size:
        block = src.read(min(size, 256 * 1024))
        if not block:
            raise ValueError('Truncated audio')
        if first:
            valid = {'wav': block.startswith(b'RIFF') and block[8:12] == b'WAVE',
                     'mp3': block.startswith(b'ID3') or (block.startswith(b'\xff') and len(block) > 1 and block[1] & 224 == 224),
                     'm4a': block[4:8] == b'ftyp'}
            if not valid[ext]:
                raise ValueError(f'Unrecognized {ext} signature')
            first = False
        size -= len(block)
        digest.update(block)
        if out is not None:
            out.write(block)
    return digest.hexdigest()


def publish_file(source, storage, ext, approved):
    with source.open('rb') as src, atomic_file(storage) as out:
        key = hash_audio(src, regular(src.fileno(), MAX_BYTES), ext, out)
        if approved is not None and key not in approved:
            return None
        out.flush()
        os.fchmod(out.fileno(), 0o644)
        os.replace(out.name, storage / f'{key}.{ext}')
        return key


def approved_hashes(path):
    with path.open('rb') as f:
        regular(f.fileno(), 70 * MAX_FILES)
        hashes = set(f.read(70 * MAX_FILES).decode('ascii').split())
    if not hashes or not all(re.fullmatch('[a-f0-9]{64}', key) for key in hashes):
        raise ValueError('Expected SHA-256 values, one per line')
    return hashes


def build_index(source, dest, credit, approved_zip=None, approved=None, originals=None):
    clean(credit, 160)
    if source.is_symlink() or dest.is_symlink() or not source.is_dir():
        raise ValueError('Use separate real source and catalog directories')
    source, dest = source.resolve(), dest.resolve()
    if source.is_relative_to(dest) or dest.is_relative_to(source):
        raise ValueError('Source and catalog must be separate')
    storage = dest / 'audio'
    storage.mkdir(parents=True, exist_ok=True)
    if storage.is_symlink():
        raise ValueError('Unsafe audio storage')
    rows = {}
    if approved_zip:
        with archive(approved_zip) as z:
            total = 0
            for number, item in enumerate(z.infolist()):
                info = archive_info(item)
                if info is None:
                    continue
                ext, title = info
                total += item.file_size
                if total > MAX_ZIP:
                    raise ValueError('Too much uncompressed audio')
                with z.open(item) as audio:
                    key = hash_audio(audio, item.file_size, ext)
                if approved is None or key in approved:
                    rows[key] = dict(id=key, ext=ext, title=title, credit=credit, member=number)
    if originals:
        if originals.is_symlink() or not originals.is_dir() or originals.resolve().is_relative_to(dest) or dest.is_relative_to(originals.resolve()):
            raise ValueError('Invalid originals directory')
        originals = originals.resolve()
    pending = [(source, source, credit)]
    if originals:
        pending.append((originals, originals, 'Smotri Sounds · CC0'))
    count = 0
    while pending:
        directory, base, by = pending.pop()
        for file in directory.iterdir():
            count += 1
            if count > 100000:
                raise ValueError('Too many files and directories')
            if file.name.startswith('.') or file.is_symlink():
                continue
            if file.is_dir():
                if len(file.relative_to(base).parts) > 24:
                    raise ValueError('Too many directory levels')
                pending.append((file, base, by))
                continue
            ext = file.suffix.lower().lstrip('.')
            if ext not in FORMATS or not file.is_file():
                continue
            try:
                title = clean(' / '.join(file.relative_to(base).with_suffix('').parts), 200)
                key = publish_file(file, storage, ext, approved)
                if key is None:
                    continue
            except (OSError, ValueError) as error:
                raise ValueError(f'{file}: {error} (maximum 64 MiB per file)') from error
            if key not in rows or title < rows[key]['title']:
                rows[key] = dict(id=key, ext=ext, title=title, credit=by)
            if len(rows) > MAX_FILES:
                raise ValueError('Too many sounds')
    if approved is not None and set(rows) != approved:
        raise ValueError('Missing approved sounds, preserving existing catalog')
    if not rows:
        raise ValueError('No valid audio, preserving existing catalog')
    entries = sorted(rows.values(), key=lambda row: (row['title'].casefold(), row['id']))
    data = json.dumps(entries, ensure_ascii=False).encode()
    if len(data) > MAX_INDEX:
        raise ValueError('Catalog is larger than 8 MiB')
    with atomic_file(dest) as out:
        out.write(data)
        out.flush()
        os.fchmod(out.fileno(), 0o644)
        os.replace(out.name, dest / 'catalog.json')
    return len(entries)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description='Publish only approved Smotri Sounds files. Existing catalog will be replaced.')
    parser.add_argument('source', type=Path)
    parser.add_argument('--dest', type=Path, default=ROOT)
    parser.add_argument('--credit', required=True)
    parser.add_argument('--approved-zip', type=Path, help='Also serve approved WAV/MP3 entries from this trusted ZIP in place')
    parser.add_argument('--approved-sha256', type=Path, help='Only include these exact hashes from both sources')
    parser.add_argument('--originals', type=Path, help='Additional directory of original Smotri CC0 effects')
    args = parser.parse_args()
    try:
        approved = approved_hashes(args.approved_sha256) if args.approved_sha256 else None
        print('Published', build_index(args.source, args.dest, args.credit, args.approved_zip, approved, args.originals), 'distinct sounds')
    except ZIP_ERRORS as error:
        parser.error(str(error))
