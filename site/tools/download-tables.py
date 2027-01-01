"""生成 README、各语言 README 和 docs/INSTALL.md 里的下载表。

用法:
  python3 -I site/tools/download-tables.py            # 按 site.js 里的版本号重写下载表
  python3 -I site/tools/download-tables.py 0.03       # 换版本号（同时改 site.js）
  python3 -I site/tools/download-tables.py --check    # 只检查，不写文件

只改两行标记之间的内容：<!-- dl:direct:语言 --> 或 <!-- dl:mirror:语言 -->，到 <!-- dl:end -->。
版本发布后再运行；表格外写着版本号的句子要另外改。
"""
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
REPO = 'https://github.com/cniu6/proxyfilter-gui'
# 第一条是表格里点开的默认线路，其余是主安装包的备用线路。
MIRRORS = ['gh-proxy.com', 'gh-proxy.org', 'ghproxy.net', 'ghfast.top']

# 每行：行名键、一般下载的文件、其他格式 [(文件, 链接文字)]
BIN = None  # “单文件程序”，按语言取
ROWS = [
    ('win', 'windows-setup.exe', [
        ('windows-x64-portable.zip', 'x64 .zip'), ('windows-x64-portable.exe', 'x64 .exe'),
        ('windows-arm64-portable.zip', 'ARM64 .zip'), ('windows-arm64-portable.exe', 'ARM64 .exe')]),
    ('win7x64', 'windows7-x64-setup.exe', [
        ('windows7-x64-web-portable.zip', '.zip'), ('windows7-x64-web-portable.exe', '.exe')]),
    ('win7x86', 'windows7-x86-setup.exe', [
        ('windows7-x86-web-portable.zip', '.zip'), ('windows7-x86-web-portable.exe', '.exe')]),
    ('macarm', 'macos-arm64.dmg', [
        ('macos-arm64.pkg', '.pkg'), ('macos-arm64-portable.zip', '.zip'), ('macos-arm64-portable', BIN)]),
    ('macx64', 'macos-x64.dmg', [
        ('macos-x64.pkg', '.pkg'), ('macos-x64-portable.zip', '.zip'), ('macos-x64-portable', BIN)]),
    ('linx64', 'linux-x64.deb', [
        ('linux-x64.rpm', '.rpm'), ('linux-x64.AppImage', '.AppImage'),
        ('linux-x64-portable.tar.gz', '.tar.gz'), ('linux-x64-portable', BIN)]),
    ('linarm', 'linux-arm64.deb', [
        ('linux-arm64.rpm', '.rpm'), ('linux-arm64.AppImage', '.AppImage'),
        ('linux-arm64-portable.tar.gz', '.tar.gz'), ('linux-arm64-portable', BIN)]),
]
FIXED = {'macx64': 'macOS Intel', 'linx64': 'Linux x64', 'linarm': 'Linux arm64'}

# 每种语言：表头三格、四个行名、单文件程序、备用、校验句、镜像说明。
# 校验句和镜像说明里的 {sums} {page} {tag} {m1}..{m4} 由脚本填。
LANGS = {
    'zh-CN': (
        ('系统', '一般下载这个', '其他格式（免安装等）'),
        ('Windows 10 / 11（x64、ARM64），Win7–8.1 自动装网页版', 'Windows 7 64 位（安装版自带浏览器）',
         'Windows 7 32 位（安装版自带浏览器）', 'macOS Apple 芯片'),
        '单文件程序', '备用',
        '校验文件：[SHA256SUMS.txt]({sums})。全部文件也在 [{tag} 发布页]({page})。Windows 7 便携版仍需要本机有 Chrome 或 Edge。',
        '直连 GitHub 较慢或打不开时用这张表，点链接直接下载。默认走 `{m1}`；主安装包打不开就点下面的备用 2（`{m2}`）、3（`{m3}`）、4（`{m4}`），其他格式打不开就把链接开头的域名换成这几个之一。这些是第三方代理，下载后请务必对照 GitHub 的 [SHA256SUMS.txt]({sums}) 核对校验值。'),
    'zh-TW': (
        ('系統', '一般下載這個', '其他格式（免安裝等）'),
        ('Windows 10 / 11（x64、ARM64），Win7–8.1 自動裝網頁版', 'Windows 7 64 位元（安裝版內含瀏覽器）',
         'Windows 7 32 位元（安裝版內含瀏覽器）', 'macOS Apple 晶片'),
        '單一執行檔', '備用',
        '校驗檔：[SHA256SUMS.txt]({sums})。全部檔案也在 [{tag} 發布頁]({page})。Windows 7 免安裝版仍需要本機有 Chrome 或 Edge。',
        '直連 GitHub 較慢或打不開時用這張表，點連結直接下載。預設走 `{m1}`；主安裝包打不開就點下面的備用 2（`{m2}`）、3（`{m3}`）、4（`{m4}`），其他格式打不開就把連結開頭的網域換成這幾個之一。這些是第三方代理，下載後請務必對照 GitHub 的 [SHA256SUMS.txt]({sums}) 核對校驗值。'),
    'en': (
        ('System', 'Most people take this', 'Other formats (portable and more)'),
        ('Windows 10 / 11 (x64, ARM64); Win7–8.1 get the web version', 'Windows 7 64-bit (installer includes a browser)',
         'Windows 7 32-bit (installer includes a browser)', 'macOS Apple Silicon'),
        'single binary', 'backup',
        'Checksums: [SHA256SUMS.txt]({sums}). Every file is also on the [{tag} release page]({page}). The Windows 7 portable files still need Chrome or Edge on the computer.',
        'If GitHub is slow or unreachable, download from this table. Links go through `{m1}`; if a main installer fails, try backup 2 (`{m2}`), 3 (`{m3}`) or 4 (`{m4}`). For other formats, swap the domain at the start of the link for one of these. They are third-party proxies, so always check the file against [SHA256SUMS.txt]({sums}) from GitHub.'),
    'ja': (
        ('システム', '通常はこれ', 'その他の形式（ポータブルなど）'),
        ('Windows 10 / 11（x64、ARM64）。Win7–8.1 には Web 版が入ります', 'Windows 7 64 ビット（インストーラーにブラウザー同梱）',
         'Windows 7 32 ビット（インストーラーにブラウザー同梱）', 'macOS Apple Silicon'),
        '単体バイナリ', '予備',
        'チェックサム：[SHA256SUMS.txt]({sums})。全ファイルは [{tag} リリースページ]({page}) にもあります。Windows 7 のポータブル版には Chrome か Edge が必要です。',
        'GitHub が遅い、またはつながらない場合はこの表からダウンロードしてください。リンクは `{m1}` を経由します。主なインストーラーが落とせないときは予備 2（`{m2}`）、3（`{m3}`）、4（`{m4}`）を使い、その他の形式はリンク先頭のドメインをこれらに置き換えてください。第三者のプロキシなので、必ず GitHub の [SHA256SUMS.txt]({sums}) で確認してください。'),
    'ko': (
        ('시스템', '보통은 이 파일', '다른 형식(포터블 등)'),
        ('Windows 10 / 11(x64, ARM64), Win7–8.1에는 웹 버전 설치', 'Windows 7 64비트(설치 파일에 브라우저 포함)',
         'Windows 7 32비트(설치 파일에 브라우저 포함)', 'macOS Apple Silicon'),
        '단일 실행 파일', '예비',
        '체크섬: [SHA256SUMS.txt]({sums}). 모든 파일은 [{tag} 릴리스 페이지]({page})에도 있습니다. Windows 7 포터블 버전은 Chrome 또는 Edge가 필요합니다.',
        'GitHub가 느리거나 접속되지 않으면 이 표에서 받으세요. 링크는 `{m1}`을 거칩니다. 주 설치 파일이 받아지지 않으면 예비 2(`{m2}`), 3(`{m3}`), 4(`{m4}`)를 쓰고, 다른 형식은 링크 앞의 도메인을 이 중 하나로 바꾸세요. 제3자 프록시이므로 반드시 GitHub의 [SHA256SUMS.txt]({sums})로 확인하세요.'),
    'es': (
        ('Sistema', 'Lo habitual', 'Otros formatos (portátiles y más)'),
        ('Windows 10 / 11 (x64, ARM64); en Win7–8.1 se instala la versión web', 'Windows 7 de 64 bits (el instalador incluye navegador)',
         'Windows 7 de 32 bits (el instalador incluye navegador)', 'macOS Apple Silicon'),
        'binario único', 'alternativa',
        'Sumas de verificación: [SHA256SUMS.txt]({sums}). Todos los archivos están también en la [página de {tag}]({page}). Las versiones portátiles para Windows 7 necesitan Chrome o Edge.',
        'Si GitHub va lento o no responde, descarga desde esta tabla. Los enlaces pasan por `{m1}`; si falla un instalador principal, prueba la alternativa 2 (`{m2}`), 3 (`{m3}`) o 4 (`{m4}`). En otros formatos, cambia el dominio del principio del enlace por uno de estos. Son proxies de terceros: comprueba siempre el archivo con [SHA256SUMS.txt]({sums}) de GitHub.'),
    'de': (
        ('System', 'Meist nimmt man', 'Andere Formate (portabel usw.)'),
        ('Windows 10 / 11 (x64, ARM64); Win7–8.1 erhalten die Web-Version', 'Windows 7 64 Bit (Installer enthält einen Browser)',
         'Windows 7 32 Bit (Installer enthält einen Browser)', 'macOS Apple Silicon'),
        'einzelne Programmdatei', 'Ausweich',
        'Prüfsummen: [SHA256SUMS.txt]({sums}). Alle Dateien liegen auch auf der [Release-Seite {tag}]({page}). Die portablen Windows-7-Dateien brauchen Chrome oder Edge.',
        'Wenn GitHub langsam oder nicht erreichbar ist, lade über diese Tabelle. Die Links laufen über `{m1}`; klappt ein Hauptinstaller nicht, nimm Ausweich 2 (`{m2}`), 3 (`{m3}`) oder 4 (`{m4}`). Bei anderen Formaten ersetze die Domain am Anfang des Links durch eine davon. Es sind Proxys von Dritten: Prüfe die Datei immer mit [SHA256SUMS.txt]({sums}) von GitHub.'),
    'fr': (
        ('Système', 'En général, prenez', 'Autres formats (portables, etc.)'),
        ('Windows 10 / 11 (x64, ARM64) ; Win7–8.1 reçoivent la version web', 'Windows 7 64 bits (l’installateur inclut un navigateur)',
         'Windows 7 32 bits (l’installateur inclut un navigateur)', 'macOS Apple Silicon'),
        'binaire seul', 'secours',
        'Sommes de contrôle : [SHA256SUMS.txt]({sums}). Tous les fichiers sont aussi sur la [page de la version {tag}]({page}). Les versions portables pour Windows 7 demandent Chrome ou Edge.',
        'Si GitHub est lent ou inaccessible, téléchargez depuis ce tableau. Les liens passent par `{m1}` ; si un installateur principal échoue, essayez le secours 2 (`{m2}`), 3 (`{m3}`) ou 4 (`{m4}`). Pour les autres formats, remplacez le domaine au début du lien par l’un d’eux. Ce sont des proxys tiers : vérifiez toujours le fichier avec le [SHA256SUMS.txt]({sums}) de GitHub.'),
    'pt-BR': (
        ('Sistema', 'Em geral, baixe', 'Outros formatos (portáteis e mais)'),
        ('Windows 10 / 11 (x64, ARM64); Win7–8.1 recebem a versão web', 'Windows 7 64 bits (o instalador inclui um navegador)',
         'Windows 7 32 bits (o instalador inclui um navegador)', 'macOS Apple Silicon'),
        'binário único', 'reserva',
        'Somas de verificação: [SHA256SUMS.txt]({sums}). Todos os arquivos também estão na [página da versão {tag}]({page}). As versões portáteis para Windows 7 precisam do Chrome ou do Edge.',
        'Se o GitHub estiver lento ou fora do ar, baixe por esta tabela. Os links passam por `{m1}`; se um instalador principal falhar, tente a reserva 2 (`{m2}`), 3 (`{m3}`) ou 4 (`{m4}`). Nos outros formatos, troque o domínio no início do link por um deles. São proxies de terceiros: confira sempre o arquivo com o [SHA256SUMS.txt]({sums}) do GitHub.'),
    'ru': (
        ('Система', 'Обычно берут', 'Другие форматы (портативные и пр.)'),
        ('Windows 10 / 11 (x64, ARM64); на Win7–8.1 ставится веб-версия', 'Windows 7, 64 бит (установщик с браузером)',
         'Windows 7, 32 бит (установщик с браузером)', 'macOS Apple Silicon'),
        'один исполняемый файл', 'запасные',
        'Контрольные суммы: [SHA256SUMS.txt]({sums}). Все файлы есть и на [странице релиза {tag}]({page}). Портативным версиям для Windows 7 нужен Chrome или Edge.',
        'Если GitHub работает медленно или недоступен, скачивайте из этой таблицы. Ссылки идут через `{m1}`; если основной установщик не скачивается, попробуйте запасные 2 (`{m2}`), 3 (`{m3}`) или 4 (`{m4}`). Для других форматов замените домен в начале ссылки на один из них. Это сторонние прокси: всегда проверяйте файл по [SHA256SUMS.txt]({sums}) с GitHub.'),
    'uk': (
        ('Система', 'Зазвичай беруть', 'Інші формати (портативні тощо)'),
        ('Windows 10 / 11 (x64, ARM64); на Win7–8.1 ставиться вебверсія', 'Windows 7, 64 біт (інсталятор із браузером)',
         'Windows 7, 32 біт (інсталятор із браузером)', 'macOS Apple Silicon'),
        'один виконуваний файл', 'запасні',
        'Контрольні суми: [SHA256SUMS.txt]({sums}). Усі файли є також на [сторінці релізу {tag}]({page}). Портативним версіям для Windows 7 потрібен Chrome або Edge.',
        'Якщо GitHub працює повільно або недоступний, завантажуйте з цієї таблиці. Посилання йдуть через `{m1}`; якщо основний інсталятор не завантажується, спробуйте запасні 2 (`{m2}`), 3 (`{m3}`) або 4 (`{m4}`). Для інших форматів замініть домен на початку посилання на один із них. Це сторонні проксі: завжди перевіряйте файл за [SHA256SUMS.txt]({sums}) з GitHub.'),
    'tr': (
        ('Sistem', 'Genellikle bu indirilir', 'Diğer biçimler (taşınabilir vb.)'),
        ('Windows 10 / 11 (x64, ARM64); Win7–8.1 web sürümünü alır', 'Windows 7 64 bit (kurulum tarayıcı içerir)',
         'Windows 7 32 bit (kurulum tarayıcı içerir)', 'macOS Apple Silicon'),
        'tek çalıştırılabilir dosya', 'yedek',
        'Sağlama toplamları: [SHA256SUMS.txt]({sums}). Tüm dosyalar [{tag} sürüm sayfasında]({page}) da bulunur. Windows 7 taşınabilir sürümleri için Chrome veya Edge gerekir.',
        'GitHub yavaşsa veya açılmıyorsa bu tablodan indirin. Bağlantılar `{m1}` üzerinden gider; ana kurulum dosyası inmezse yedek 2 (`{m2}`), 3 (`{m3}`) veya 4 (`{m4}`) bağlantısını deneyin. Diğer biçimlerde bağlantının başındaki alan adını bunlardan biriyle değiştirin. Bunlar üçüncü taraf vekil sunuculardır; dosyayı her zaman GitHub’daki [SHA256SUMS.txt]({sums}) ile doğrulayın.'),
    'ar': (
        ('النظام', 'يختار معظم المستخدمين', 'صيغ أخرى (محمولة وغيرها)'),
        ('Windows 10 / 11 (x64 وARM64)؛ يحصل Win7–8.1 على نسخة الويب', 'Windows 7 بنظام 64 بت (المثبّت يتضمن متصفحًا)',
         'Windows 7 بنظام 32 بت (المثبّت يتضمن متصفحًا)', 'macOS Apple Silicon'),
        'ملف تنفيذي منفرد', 'بديل',
        'ملف التحقق: [SHA256SUMS.txt]({sums}). جميع الملفات موجودة أيضًا في [صفحة الإصدار {tag}]({page}). تحتاج النسخ المحمولة لنظام Windows 7 إلى Chrome أو Edge.',
        'إذا كان GitHub بطيئًا أو لا يفتح فنزّل من هذا الجدول. تمر الروابط عبر `{m1}`؛ وإذا تعذر تنزيل المثبّت الرئيسي فجرّب البديل 2 (`{m2}`) أو 3 (`{m3}`) أو 4 (`{m4}`). وللصيغ الأخرى استبدل بالنطاق في أول الرابط أحد هذه النطاقات. هذه وسائط تابعة لجهات خارجية، فتحقق دائمًا من الملف باستخدام [SHA256SUMS.txt]({sums}) من GitHub.'),
    'he': (
        ('מערכת', 'בדרך כלל מורידים', 'פורמטים אחרים (ניידים ועוד)'),
        ('Windows 10 / 11 (x64, ARM64); ב-Win7–8.1 מותקנת גרסת הווב', 'Windows 7 64 סיביות (ההתקנה כוללת דפדפן)',
         'Windows 7 32 סיביות (ההתקנה כוללת דפדפן)', 'macOS Apple Silicon'),
        'קובץ הרצה יחיד', 'גיבוי',
        'סכומי ביקורת: [SHA256SUMS.txt]({sums}). כל הקבצים נמצאים גם ב[דף הגרסה {tag}]({page}). הגרסאות הניידות ל-Windows 7 דורשות Chrome או Edge.',
        'אם GitHub איטי או לא נגיש, הורידו מהטבלה הזו. הקישורים עוברים דרך `{m1}`; אם קובץ ההתקנה הראשי לא יורד, נסו את גיבוי 2 (`{m2}`), 3 (`{m3}`) או 4 (`{m4}`). בפורמטים אחרים החליפו את שם המתחם שבתחילת הקישור באחד מהם. אלה שרתי תיווך של צד שלישי, לכן ודאו תמיד את הקובץ מול [SHA256SUMS.txt]({sums}) מ-GitHub.'),
}

MARK = re.compile(r'(<!-- dl:(direct|mirror):([\w-]+) -->\n\n)(.*?)(\n\n<!-- dl:end -->)', re.S)


def block(kind, lang, ver):
    head, names, binary, backup, checks, note = LANGS[lang]
    tag = f'v{ver}'
    base = f'{REPO}/releases/download/{tag}'
    fill = {'sums': f'{base}/SHA256SUMS.txt', 'page': f'{REPO}/releases/tag/{tag}', 'tag': tag,
            **{f'm{i}': m for i, m in enumerate(MIRRORS, 1)}}
    row_names = dict(zip(('win', 'win7x64', 'win7x86', 'macarm'), names), **FIXED)

    def url(suffix, mirror=None):
        direct = f'{base}/ProxyFilterGUI-{ver}-{suffix}'
        return f'https://{mirror}/{direct}' if mirror else direct

    first = MIRRORS[0] if kind == 'mirror' else None
    rows = ['| ' + ' | '.join(head) + ' |', '| --- | --- | --- |']
    for key, main, others in ROWS:
        usual = f'[{main}]({url(main, first)})'
        if kind == 'mirror':
            spares = ' · '.join(f'[{i}]({url(main, m)})' for i, m in enumerate(MIRRORS[1:], 2))
            usual += f'<br>{backup} {spares}'
        rest = ' · '.join(f'[{label or binary}]({url(f, first)})' for f, label in others)
        rows.append(f'| {row_names[key]} | {usual} | {rest} |')
    table = '\n'.join(rows)
    if kind == 'mirror':
        return f'{note.format(**fill)}\n\n{table}'
    return f'{table}\n\n{checks.format(**fill)}'


def targets():
    return [ROOT / 'README.md', ROOT / 'docs/INSTALL.md', *sorted((ROOT / 'docs/readme').glob('README.*.md'))]


def main():
    args = sys.argv[1:]
    check = '--check' in args
    args = [a for a in args if a != '--check']
    site = ROOT / 'site/js/site.js'
    script = site.read_text(encoding='utf-8')
    ver = args[0] if args else re.search(r"const ASSET_VER = '([\d.]+)'", script)[1]
    if not re.fullmatch(r'\d+(\.\d+)+', ver):
        sys.exit(f'版本号不对: {ver}')

    stale = []
    new_script = re.sub(r"(const ASSET_VER = ')[\d.]+'", rf"\g<1>{ver}'", script)
    # 官网的表格由 site.js 现场画，这里核对两边的文件清单一致。
    listed = set(re.findall(r"file\('([\w.-]+)'", new_script))
    wanted = {f for _, main_file, others in ROWS for f in [main_file, *(o[0] for o in others)]}
    if listed != wanted:
        sys.exit(f'site.js 与本脚本的文件清单不一致: {sorted(listed ^ wanted)}')
    if new_script != script:
        stale.append(site)
        if not check:
            site.write_text(new_script, encoding='utf-8', newline='\n')

    for path in targets():
        text = path.read_text(encoding='utf-8')
        if not MARK.search(text):
            sys.exit(f'{path.relative_to(ROOT)} 里没有下载表标记')
        new = MARK.sub(lambda m: m[1] + block(m[2], m[3], ver) + m[5], text)
        if new != text:
            stale.append(path)
            if not check:
                path.write_text(new, encoding='utf-8', newline='\n')

    names = ', '.join(str(p.relative_to(ROOT)) for p in stale)
    if check and stale:
        sys.exit(f'下载表过期，运行 python3 -I site/tools/download-tables.py: {names}')
    print(f'v{ver}: ' + (f'已更新 {names}' if stale else '下载表是最新的'))


if __name__ == '__main__':
    main()
