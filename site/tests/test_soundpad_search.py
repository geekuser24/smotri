import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from fastapi.testclient import TestClient
import server
import soundpad
import soundpad_search as search


class SoundSearchTests(unittest.TestCase):
    def test_multilingual_intersection(self):
        index = search.Index()
        index.add('a', 'One', 'Fixture', ['laugh', 'cat'], 'ru')
        index.add('b', 'Two', 'Fixture', ['laugh', 'dog'], 'uk')
        index.add('c', 'Three', 'Fixture', ['cat'], 'us')
        index.finish()
        terms = ['cat laugh', 'кот смеётся', 'сміх кота', 'risa de gato',
                 'risada de gato', 'lachen katze', 'rire de chat', 'risata gatto',
                 'kucing tertawa', '猫が笑う', '고양이 웃음', '猫笑']
        self.assertEqual(len(terms), len(search.LANGUAGES))
        for term in terms:
            with self.subTest(term=term):
                self.assertEqual(index.search(term, 'animals'), ['a'])
                self.assertEqual(index.search(term, 'us'), [])
        self.assertEqual(set(index.search('cvt[', '')), {'a', 'b'})
        for term in ('Кот', 'rjn', 'сфе', 'kätzchen', 'КОТЁНОК'):
            self.assertEqual(set(index.search(term, '')), {'a', 'c'}, term)

    def test_vocabulary_in_each_language(self):
        index = search.Index()
        samples = []
        for filename in ('soundpad_terms.tsv', 'soundpad_bank.tsv'):
            for line in Path(search.__file__).with_name(filename).read_text(encoding='utf8').splitlines():
                if not line or line.startswith('#'):
                    continue
                tag, *cells = line.split('\t')
                self.assertEqual(len(cells), len(search.LANGUAGES))
                index.add(tag, 'fixture', 'Test', [tag], '')
                samples.extend((tag, cell.split('|')[0]) for cell in cells)
        index.finish()
        for tag, term in samples:
            self.assertIn(tag, index.search(term, ''), (tag, term))

    def test_ranking_and_typo(self):
        index = search.Index()
        index.add('a', 'Keyboard', 'SFX Bank', [], '')
        index.add('b', 'Keyboard typing', 'SFX Bank', [], '')
        index.add('c', 'Reload Gun Sound', 'Fixture', ['weapon'], '')
        index.add('d', 'Pistol', 'Fixture', ['weapon'], '')
        index.finish()
        self.assertEqual(index.search('keyboard', 'bank'), ['a', 'b'])
        self.assertEqual(index.search('клавитура', ''), ['a', 'b'])
        self.assertEqual(index.search('перезарядка', 'impacts')[0], 'c')
        self.assertEqual(index.search('шум ветра', ''), [])
        self.assertEqual(index.search('?!', ''), [])

    def test_filters_pagination_and_invalid_metadata(self):
        rows = [dict(id=f'{i:064x}', ext='mp3', title=f'Fixture {i}', credit='Test',
                     tags=['game'] if i else ['laugh'], region='ru') for i in range(32)]
        with tempfile.TemporaryDirectory() as d, patch.object(soundpad, 'ROOT', Path(d)), \
                TestClient(server.app, base_url='https://smotri.cc') as client:
            path = Path(d) / 'catalog.json'
            path.write_text(json.dumps(rows))

            def get(**params):
                return client.get('/api/soundpad/smotri', params=params)

            first = get(category='games').json()
            self.assertTrue(first['next'])
            self.assertEqual(first, get(name='#games').json())
            last = get(category='games', page=2).json()
            self.assertFalse(last['next'])
            self.assertEqual([x['id'] for x in first['results'] + last['results']], [x['id'] for x in rows[1:]])
            self.assertEqual(get(name='#ru смех').json()['results'][0]['id'], rows[0]['id'])
            self.assertEqual(get(name='#games смех').json()['results'], [])
            self.assertEqual(get(category='../audio').status_code, 400)
            self.assertEqual(get(name='x' * 101).status_code, 422)
            for change in (dict(region='fake'), dict(tags=['uk']), dict(tags=[{}]), dict(tags=['cat'] * 25)):
                path.write_text(json.dumps([dict(rows[0], **change)]))
                self.assertEqual(get().status_code, 503)
