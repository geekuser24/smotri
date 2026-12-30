"""In-memory multilingual search for the Smotri catalog only.

The two dictionaries are deployed with the site. No external API, transcription,
client locale or per-user history is used. Original titles and URLs stay intact.
"""
from collections import defaultdict
from functools import lru_cache
from pathlib import Path
import re
import unicodedata

LANGUAGES = 'en ru uk es pt-br de fr it id ja ko zh-cn'.split()
# A sound may appear in several virtual folders. IDs remain independent of UI locale.
FOLDERS = {
    'memes': 'meme funny cartoon anime fart burp',
    'voices': 'voice',
    'games': 'game',
    'reactions': 'reaction surprise fail angry hello laugh applause scream cry win sad confusion happy scared',
    'animals': 'animal cat dog pig chicken frog bird horse',
    'alerts': 'alert siren alarm bell message phone notification error censor',
    'impacts': 'hit punch slap explosion metal glass crash shot weapon sword bomb bass drum knock',
    'transitions': 'transition whoosh slide zoom rise cut glitch rewind spin flash slow tape',
    'foley': 'step jump car train horn click keyboard button camera money paper pencil drawing clothes door pop '
             'snap lighter sizzle eating whistle crackle',
    'atmospheres': 'ambient tension noise horror wind fire water radio retro projector music magic',
}
CATEGORIES = frozenset(FOLDERS) | {'bank', 'originals', 'ru', 'us', 'uk'}
# Directed relationships keep broad searches useful without treating every impact
# as a punch or every game effect as a gunshot.
RELATED = {
    'cat': 'animal', 'dog': 'animal', 'bird': 'animal', 'chicken': 'bird animal',
    'frog': 'animal', 'horse': 'animal', 'pig': 'animal', 'laugh': 'funny reaction',
    'cry': 'sad reaction', 'scared': 'horror reaction', 'confusion': 'reaction',
    'angry': 'reaction', 'surprise': 'reaction', 'win': 'reaction', 'fail': 'reaction',
    'siren': 'alarm alert', 'alarm': 'alert', 'message': 'notification', 'error': 'alert',
    'phone': 'notification', 'notification': 'message', 'bell': 'alert', 'button': 'click',
    'shutter': 'camera click', 'keyboard': 'click', 'camera': 'shutter',
    'marker': 'drawing', 'pencil': 'drawing', 'vinyl': 'retro', 'vhs': 'retro tape',
    'whoosh': 'transition', 'slide': 'transition', 'rise': 'transition', 'zoom': 'transition',
    'rewind': 'transition', 'spin': 'transition', 'glitch': 'noise', 'punch': 'hit',
    'slap': 'hit', 'knock': 'hit', 'crash': 'hit', 'bomb': 'explosion weapon',
    'sword': 'weapon', 'shot': 'weapon', 'running': 'step fast', 'lighter': 'fire',
}
# Alternate spellings for recurring names, search phrases and clip-specific terms.
EXTRA = {
    'minecraft': 'майнкрафт|майн|майнкрафта|майнкрафте|майнкрафту|mine craft|マインクラフト|我的世界|마인크래프트',
    'roblox': 'роблокс|роблокса|роблоксе|роблоксом|роблакс|ロブロックス|로블록스|罗布乐思',
    'gta': 'гта|гта5|гта 5|gta6|gta5|gta v|grand theft auto',
    'csgo': 'counter strike|кс|кс го|ксго|кс2|cs|cs go|cs2|cs 2|кс 2|контра',
    'dota': 'дота|доты|дота 2|дота2|dota2|доте',
    'fnaf': 'фнаф|фнафа|fnaf2|five nights at freddys',
    'fortnite': 'фортнайт|фортнайта', 'rust': 'раст|раста',
    'discord': 'дискорд|дискорда|дискорде|дс|ディスコード|디스코드',
    'windows': 'винда|виндовс|виндоус|винды|виндовз',
    'iphone': 'айфон|айфона|айфоне|айфоновский|айфоновское|айфоновские',
    'apple': 'эпл|эппл|апл|эпл пэй|эппл пей',
    'mellstroy': 'меллстрой|мелстрой|мелстройка|мелстроя|меллстроя|melstroy',
    's1mple': 'симпл|симпла', 'kava': 'кава|кавы|каву',
    'spongebob': 'sponge bob|губка боб|спанч боб|спанчбоб',
    'vine': 'вайн|вайн бум|vine boom|вайнбум|вин бум',
    'boom': 'бум|бабах|ба бам', 'bruh': 'брух|бру|брах',
    'cat': 'кошачий|кошачья|котейка|котиком|кошкой|котом|котика|котят|кошак|кошка мяукает|мяукающий|мяуканье|мяукает|мяучит|meows|purring cat',
    'laugh': 'хах|ахах|ахаха|ржать|ржака|ржет|ржёт|смеющийся|смеющаяся|смеха|смешки|laughs|lachende|lachender|lachendes|qui rit|che ride|que se ríe|que ri',
    'dog': 'собаки|собачий|лает|лающий|песик|гавкает|гав гав',
    'keyboard': 'клавиатуре|печати|стук по клавишам|по клавишам|клавишам|клавиши клавиатуры|пишет текст|печатание|печатания|печатание текста|печатания текста|тайпинг|нажатие клавиш',
    'censor': 'zapikivanie|запикали|запикать маты|запикивание мата|запикивание матов|цензурный писк|закрыть мат|запикивать|запикать ругань|запикать матом',
    'phone': 'мобилка|мобильник|телефонный|телефоне|телефону',
    'metal': 'металлу|металлом|металлического|железу|железа|металлические',
    'glass': 'стеклу|стекла|стеклянный|разбитое стекло|разбилось стекло|бьющееся стекло|звон стекла',
    'hit': 'ударяет|ударом|ударов|ударить|импакты', 'shot': 'стрельбы|стреляют|стрельба|выстрелов|стреляет',
    'notification': 'уведомляшки|оповещений|пуш уведомление|уведомлении',
    'camera': 'полароид|polaroid|сфотографировать|фотографирование',
    'shutter': 'shutters|затвор фотоаппарата|щелчок камеры|щелк фотоаппарата',
    'door': 'дверью|дверь|двери', 'alarm': 'будильника|будильник|сигнализация',
    'tension': 'драматичный|драматический|напряжения|саспенс|драма|эпичный|dramatic',
    'money': 'деньгами|звон монет|дзынь|звон кассы|звук оплаты|кассовый чек|звон денег',
    'game': 'из игры|игровые|игровых|игровая|игрового',
    'reload': 'перезарядка|перезарядить|перезарядки|перезарядка оружия|reloading|reload gun',
    'applause': 'хлопанье в ладоши|хлопки в ладоши|хлопают в ладоши|аплодировать',
    'fail': 'гейм овер|игра окончена|конец игры|потрачено',
    'wind': 'шум ветра|ветер дует|ветерок',
    'rain': 'шум дождя|дождя|дождь|rainfall|ливень|дождик',
    'city': 'шум города|город|города|городской|улицы города|city noise|traffic',
    'factory': 'завод|фабрика|производство|завода|фабрики|шум завода|заводской',
    'outdoor': 'улица|улицы|на улице|шум улицы|улице|снаружи|outdoors|street',
    'server room': 'серверная|серверной|шум серверов|дата центр|серверы|server room',
    'radiation': 'радиация|радиации|гейгер|счетчик гейгера|geiger|geiger counter',
    'rustle': 'шорох|шуршание|шелест|шелестит|шуршит',
    'tear': 'rip|рвется|порвали|разрыв|разрывается|разорвали|рвут|рвать|tearing|ripping',
    'shatter': 'разбитие|бьется|разбивается|разбитого|битое|разбили|разбить|break|breaking',
    'power': 'мощный|мощные|сильный|мощного|hard|big|сильного|heavy|powerful',
    'echo': 'эхо|эхом|эхо эффект|reverb',
    'radio': 'старое радио|шум радио|радиопомехи',
    'whoosh': 'вжухи|свистом|вжухом|шух|взмах|переход со свистом|пролетает|вуши',
    'transition': 'перехода|переходов|переходом|склейка|смена кадра',
    'scream': 'визга|орущий|орут|вопит|орет|кричащий|заорал|заорала',
    'explosion': 'взорвался|взрывается|взрыва|взрывов|взрывной',
    'loud': 'громче|громкое|громкого|громко', 'fast': 'быстрого|резкий|быстрая',
    'ambient': 'атмосферный|эмбиент|окружающая среда', 'water': 'дождь|дождя|rain|капли|капля|капелька',
    'cry': 'рыдание|ревёт|ревут|ревущий|рыдающий',
    'oof': 'уф|ооф|уфф|оуф|звук смерти роблокс',
    'pistol': 'пистолет|пистолета|пистолетом|pistol shot|пистолетный',
    'bark': 'лает|лай|гав|гавкает|гав гав|barking|woof|ladrido|吠える|犬の鳴き声|狗叫',
    'meow': 'мяу|мяукание|мяуканье|мяукает|мяукающий|nyaa|m e o w|miau|猫叫|猫の鳴き声|야옹|miaulement|miagolio|miado|maullido',
    'bank': 'sfx bank|банк звуков', 'originals': 'cc0|оригинальные эффекты',
    'ru': 'россия|русские|русский|русская|russia|russian|ру',
    'us': 'usa|сша|америка|американские|american|united states',
    'uk': 'gb|великобритания|великобритании|британия|англия|британские|british|britain|united kingdom',
}
SKIP = frozenset(('sound sounds audio effect effects sfx звук звуки звуком звучит звучание звуков звука аудио '
                  'эффект эффекты эффектов для монтажа найди найти нужен нужна нужны хочу покажи как по со из на в с '
                  'шуми a the of for de del do da di du la le el un uma des der das die ein von mit '
                  'звуки звуку знайди мені sonido sonidos efectos som sons effet effets son bruit klang '
                  'suono suoni effetto suara efek bunyi').split())
# Preserve Hangul syllables, kana voicing and Ukrainian letters. Fold accents
# only on Latin letters. Some imported names mix Cyrillic lookalikes and Latin.
LOOKALIKE = str.maketrans('авсенікмортхуս', 'abcehikmoptxyu')
LATIN = re.compile('[a-z]')
CYRILLIC = re.compile('[а-яіїєґ]')
CJK = re.compile('[一-鿿ぁ-ヿ가-힣]')
RU_KEYS = str.maketrans("qwertyuiop[]asdfghjkl;'zxcvbnm,.", 'йцукенгшщзхъфывапролджэячсмитьбю')
EN_KEYS = {v: k for k, v in RU_KEYS.items()}


def normalize(text):
    text = unicodedata.normalize('NFKC', text).casefold().replace('ё', 'е')
    text = ''.join(unicodedata.normalize('NFD', c)[0] if 'LATIN' in unicodedata.name(c, '') else c for c in text)
    words = re.findall(r'[^\W_]+', text)
    for i, word in enumerate(words):
        if LATIN.search(word) and (CYRILLIC.search(word) or 'ս' in word):
            if not CYRILLIC.search(word.translate(LOOKALIKE)):
                words[i] = word.translate(LOOKALIKE)
            else:
                words[i] = word.translate(str.maketrans('aceopxy', 'асеорху'))
    return re.sub(r'(?<!\w)(?:[a-z] ){2,}[a-z](?!\w)', lambda m: m[0].replace(' ', ''), ' '.join(words))


def variants(word):
    # The length and number of words in each request are bounded upstream.
    for i in range(len(word)):
        yield word[:i] + word[i+1:]


def one_edit(a, b):
    if len(a) != len(b):
        return a in variants(b) if len(a) < len(b) else b in variants(a)
    diff = [i for i, (x, y) in enumerate(zip(a, b)) if x != y]
    return (len(diff) == 1 or (len(diff) == 2 and diff[1] == diff[0] + 1
            and a[diff[0]] == b[diff[1]] and a[diff[1]] == b[diff[0]]))


@lru_cache(maxsize=1)
def vocabulary():
    aliases = defaultdict(set)
    concepts = set()
    for filename in ('soundpad_terms.tsv', 'soundpad_bank.tsv'):
        for line in Path(__file__).with_name(filename).read_text(encoding='utf8').splitlines():
            if not line or line.startswith('#'):
                continue
            fields = line.split('\t')
            tag = fields[0]
            if len(fields) != len(LANGUAGES)+1 or not all(fields) or tag in concepts:
                raise ValueError('Invalid sound vocabulary')
            concepts.add(tag)
            for cell in fields[1:]:
                for phrase in cell.split('|'):
                    aliases[normalize(phrase)].add(tag)
    for tag, phrases in EXTRA.items():
        concepts.add(tag)
        for phrase in phrases.split('|'):
            aliases[normalize(phrase)].add(tag)
    for tag in concepts:
        aliases[tag].add(tag)
    aliases.pop('', None)
    return dict(aliases), concepts


def phrases(words):
    for start in range(len(words)):
        for end in range(start+1, min(start+6, len(words))+1):
            yield ' '.join(words[start:end])


def tags_for(title, credit, tags, region, aliases):
    tokens = title.split()
    inferred = set()
    for part in phrases(tokens):
        inferred.update(aliases.get(part, ()))
    # These are region selectors, not words like "us" in a spoken phrase.
    inferred.difference_update(CATEGORIES)
    # User-curated semantics outrank title guesses. A word like 'no' or 'what'
    # buried in a long quote should still match literally, without polluting filters.
    if tags:
        for tag in ('hello', 'no', 'yes', 'confusion', 'hit', 'game', 'voice', 'cat', 'dog', 'fire', 'alert'):
            if tag not in tags:
                inferred.discard(tag)
    if 'm e o w' in title or 'meow' in tokens:
        inferred.add('cat')
    if 'camera' in inferred:
        inferred.discard('shot')
    if 'taco bell' in title:
        inferred.discard('eating')
    if 'metal gear' in title:
        inferred.discard('metal')
    if 'vine boom' in title:
        inferred.discard('explosion')
    if 'radiation' in tokens:
        inferred.update(('noise', 'electronic'))
    if 'data transfer' in title:
        inferred.update(('electronic', 'notification'))
    if 'gta' in inferred:
        inferred.add('game')
    if 'vinyl' in inferred or 'vhs' in inferred:
        inferred.add('retro')
    if 'gun' in tokens:
        inferred.add('weapon')
    if 'cc0' in credit.split():
        inferred.add('originals')
    if 'sfx bank' in credit:
        inferred.add('bank')
    if region:
        inferred.add(region)
    direct = set(tags) | inferred
    related = set()
    for tag in direct:
        related.update(RELATED.get(tag, '').split())
    return direct, related - direct, inferred


def parts(text, aliases):
    # Prefer the longest known phrase, e.g. "cash register" or "запикивание мата".
    words = text.split()
    start = 0
    while start < len(words):
        for end in range(min(start+6, len(words)), start, -1):
            phrase = ' '.join(words[start:end])
            if phrase in aliases:
                yield phrase
                start = end
                break
        else:
            word = words[start]
            if CJK.search(word):
                # Chinese and Japanese often omit spaces. Match dictionary spans,
                # leaving grammatical particles out of the query.
                pos = 0
                found = False
                while pos < len(word):
                    for end in range(min(pos+18, len(word)), pos, -1):
                        if word[pos:end] in aliases:
                            yield word[pos:end]
                            found = True
                            pos = end
                            break
                    else:
                        pos += 1
                if not found:
                    yield word
            elif word not in SKIP:
                yield word
            start += 1


class Index:
    """Immutable postings by title word, concept and virtual folder."""

    def __init__(self):
        self.aliases, self.concepts = vocabulary()
        self.titles = {}
        self.words = defaultdict(set)
        self.direct = defaultdict(set)
        self.named = defaultdict(set)
        self.related = defaultdict(set)
        self.categories = defaultdict(set)
        self.credits = defaultdict(set)
        self.near = defaultdict(set)
        self.prefix = defaultdict(set)

    def add(self, name, title, credit, tags, region):
        if (not isinstance(tags, list) or len(tags) > 24 or
                any(not isinstance(t, str) or t not in self.concepts or t in CATEGORIES for t in tags)
                or region not in ('', 'ru', 'us', 'uk')):
            raise ValueError('Invalid sound tags or region')
        title = normalize(title)
        credit = normalize(credit)
        self.titles[name] = title
        for word in title.split():
            self.words[word].add(name)
        for word in credit.split():
            self.credits[word].add(name)
        direct, related, inferred = tags_for(title, credit, tags, region, self.aliases)
        for tag in inferred:
            self.named[tag].add(name)
        for concept in direct:
            self.direct[concept].add(name)
        for concept in related:
            self.related[concept].add(name)
        for category, group in FOLDERS.items():
            if not (direct | related).isdisjoint(group.split()):
                self.categories[category].add(name)
        for source in direct & CATEGORIES:
            self.categories[source].add(name)

    def finish(self):
        for word in self.aliases.keys() | self.words.keys():
            if ' ' in word or not 3 <= len(word) <= 32:
                continue
            self.prefix[word[:3]].add(word)
            if len(word) >= 4:
                for variant in variants(word):
                    self.near[variant].add(word)

    def match(self, token):
        scores = {}

        def add(names, score):
            for name in names:
                if score > scores.get(name, 0):
                    scores[name] = score

        def exact(word, score):
            add(self.words.get(word, ()), score)
            # Two matching tags beat one vague match (e.g. bark vs. any dog).
            bonus = defaultdict(int)
            for tag in self.aliases.get(word, ()):
                for name in self.named.get(tag, ()):
                    bonus[name] += 9
                add(self.direct.get(tag, ()), score - 13)
                add(self.related.get(tag, ()), score - 25)
            for name, value in bonus.items():
                scores[name] = max(scores.get(name, 0), score - 13 + value)

        exact(token, 100)
        add(self.credits.get(token, ()), 45)
        if ' ' in token or len(token) < 3 or len(token) > 32:
            return scores
        if not scores:
            # Try mistyped keyboard layouts before considering typos.
            for table in (EN_KEYS, RU_KEYS):
                alternate = token.translate(table)
                if alternate != token:
                    exact(alternate, 85)
        if not scores:
            for word in self.prefix.get(token[:3], ()):
                if word.startswith(token):
                    exact(word, 72)
        if not scores and len(token) >= 4:
            candidates = set(self.near.get(token, ()))
            for variant in variants(token):
                candidates.update(self.near.get(variant, ()))
                if variant in self.words or variant in self.aliases:
                    candidates.add(variant)
            for word in candidates:
                if one_edit(token, word):
                    exact(word, 60)
        return scores

    def search(self, name, category):
        selected = self.categories.get(category, set()) if category else self.titles.keys()
        if not name:
            return [key for key in self.titles if key in selected]
        text = normalize(name)
        if not text:
            return []
        tokens = list(dict.fromkeys(parts(text, self.aliases)))
        # A wrong keyboard layout can turn the last letter into punctuation
        # (e.g. "cvt[" for "смех"). Try the raw key sequence before stripping it.
        if any(c in name for c in "[];',.") and LATIN.search(name.casefold()):
            alternate = normalize(name.casefold().translate(RU_KEYS))
            if alternate in self.aliases and text not in self.aliases:
                tokens = [alternate]
        # Require every meaningful term. A literal title is always eligible,
        # even when it contains a stopword or is also a tag in another language.
        hits = {}
        for index, term in enumerate(tokens):
            match = self.match(term)
            if not index:
                hits = {key: value for key, value in match.items() if key in selected}
            else:
                hits = {key: value + match[key] for key, value in hits.items() if key in match}
            if not hits:
                break
        partial = {}
        for key in selected:
            title = self.titles[key]
            if text == title:
                hits[key] = 100000
            elif (' ' + text + ' ') in (' ' + title + ' '):
                hits[key] = 50000 + hits.get(key, 0)
            elif len(text) >= 3 and text in title:
                partial[key] = 1
        if not hits:
            hits = partial
        return sorted(hits, key=lambda key: (-hits[key], len(self.titles[key]), self.titles[key], key))
