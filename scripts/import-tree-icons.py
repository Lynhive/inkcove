#!/usr/bin/env python3
"""Import a curated, offline SVG path catalog for the tree icon picker.

The importer is intentionally networked only when maintaining the checked-in
catalog. The application consumes the generated JSON and has no network
dependency. Every upstream revision is pinned below; unsupported SVG features
fail that icon closed so no painted content is silently lost.
"""

from __future__ import annotations

import concurrent.futures
import hashlib
import json
import math
import re
import sys
import urllib.error
import urllib.request
import urllib.parse
import xml.etree.ElementTree as ET
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "rust/crates/mochi-app/assets"
OUTPUT = ASSETS / "tree-icons.json"

FLUENT_REPO = "microsoft/fluentui-emoji"
FLUENT_COMMIT = "1ffb34c752ecf5d402f04cfb4b392c77f57c54bc"
PHOSPHOR_REPO = "phosphor-icons/core"
PHOSPHOR_COMMIT = "2b75f3ad12b420c9504ef05df8d2564a28f8500e"
MINIMUM_PER_SOURCE = 80


# key, Chinese label, stable Chinese category, English label, Fluent folder,
# Phosphor fill asset basename, extra Chinese terms, extra English terms.
# The English source labels and both repositories' basenames are also emitted
# as searchable metadata in tree-icons.json.
CONCEPTS = (
    ("Books", "书籍", "学习", "Books", "Books", "books", "书,阅读", "reading"),
    ("OpenBook", "打开的书", "学习", "Open book", "Open book", "book-open", "阅读", "read"),
    ("Notebook", "笔记本", "学习", "Notebook", "Notebook", "notebook", "笔记", "notes"),
    ("Memo", "便笺", "办公", "Memo", "Memo", "note-pencil", "备忘录", "memo"),
    ("Pencil", "铅笔", "学习", "Pencil", "Pencil", "pencil", "书写", "write"),
    ("Pen", "钢笔", "办公", "Pen", "Pen", "pen", "书写", "write"),
    ("Briefcase", "公文包", "办公", "Briefcase", "Briefcase", "briefcase", "工作", "work"),
    ("Folder", "文件夹", "办公", "File folder", "File folder", "folder", "文件,目录", "file,directory"),
    ("OpenFolder", "打开的文件夹", "办公", "Open file folder", "Open file folder", "folder-open", "文件,目录", "file,directory"),
    ("Bookmark", "书签", "学习", "Bookmark", "Bookmark", "bookmark", "收藏", "save"),
    ("Paperclip", "回形针", "办公", "Paperclip", "Paperclip", "paperclip", "附件", "attachment"),
    ("GraduationCap", "毕业帽", "学习", "Graduation cap", "Graduation cap", "graduation-cap", "毕业,教育", "graduation,education"),
    ("Brain", "大脑", "学习", "Brain", "Brain", "brain", "思考,智能", "think,intelligence"),
    ("School", "学校", "学习", "School", "School", "student", "教育,学生", "education,student"),
    ("Microscope", "显微镜", "技术", "Microscope", "Microscope", "microscope", "实验,科学", "lab,science"),
    ("TestTube", "试管", "技术", "Test tube", "Test tube", "test-tube", "实验,科学", "lab,science"),
    ("Atom", "原子", "技术", "Atom symbol", "Atom symbol", "atom", "科学,物理", "science,physics"),
    ("Dna", "DNA", "技术", "DNA", "Dna", "dna", "基因,生物", "gene,biology"),
    ("Calculator", "计算器", "学习", "Calculator", "Calculator", "calculator", "计算,数学", "calculate,math"),
    ("Calendar", "日历", "办公", "Calendar", "Calendar", "calendar", "日期,计划", "date,plan"),
    ("SpiralCalendar", "线圈日历", "办公", "Spiral calendar", "Spiral calendar", "calendar-dots", "日期,计划", "date,plan"),
    ("Clock", "时钟", "生活", "Clock", "Clock", "clock", "时间", "time"),
    ("AlarmClock", "闹钟", "生活", "Alarm clock", "Alarm clock", "alarm", "提醒", "reminder"),
    ("Clipboard", "剪贴板", "办公", "Clipboard", "Clipboard", "clipboard", "清单,记录", "checklist,record"),
    ("Printer", "打印机", "办公", "Printer", "Printer", "printer", "打印,设备", "print,device"),
    ("Envelope", "信封", "办公", "Envelope", "Envelope", "envelope", "邮件,信件", "mail,letter"),
    ("InboxTray", "收件箱", "办公", "Inbox tray", "Inbox tray", "tray-arrow-down", "收件,邮件", "inbox,mail"),
    ("OutboxTray", "发件箱", "办公", "Outbox tray", "Outbox tray", "tray-arrow-up", "发送,邮件", "outbox,send"),
    ("BarChart", "柱状图", "办公", "Bar chart", "Bar chart", "chart-bar", "统计,数据", "statistics,data"),
    ("ChartIncreasing", "趋势图", "办公", "Chart increasing", "Chart increasing", "chart-line-up", "增长,数据", "growth,data"),
    ("FileCabinet", "文件柜", "办公", "File cabinet", "File cabinet", "archive", "归档,文件", "archive,file"),
    ("DesktopComputer", "台式电脑", "技术", "Desktop computer", "Desktop computer", "desktop", "计算机,设备", "computer,device"),
    ("Laptop", "笔记本电脑", "技术", "Laptop", "Laptop", "laptop", "计算机,设备", "computer,device"),
    ("Keyboard", "键盘", "技术", "Keyboard", "Keyboard", "keyboard", "输入,设备", "input,device"),
    ("ComputerMouse", "电脑鼠标", "技术", "Computer mouse", "Computer mouse", "mouse", "输入,设备", "input,device"),
    ("MobilePhone", "手机", "技术", "Mobile phone", "Mobile phone", "phone", "电话,设备", "telephone,device"),
    ("Camera", "相机", "生活", "Camera", "Camera", "camera", "摄影,照片", "photo,photography"),
    ("VideoCamera", "摄像机", "生活", "Movie camera", "Movie camera", "video", "录像,视频", "recording,video"),
    ("Headphones", "耳机", "生活", "Headphone", "Headphone", "headphones", "音频,音乐", "audio,music"),
    ("Microphone", "麦克风", "生活", "Microphone", "Microphone", "microphone", "录音,音频", "recording,audio"),
    ("Speaker", "扬声器", "生活", "Speaker high volume", "Speaker high volume", "speaker-high", "音频,声音", "audio,sound"),
    ("Battery", "电池", "技术", "Battery", "Battery", "battery-full", "电量,电源", "charge,power"),
    ("Gear", "齿轮", "技术", "Gear", "Gear", "gear", "设置,机械", "settings,mechanical"),
    ("Robot", "机器人", "技术", "Robot", "Robot", "robot", "自动化,人工智能", "automation,AI"),
    ("Rocket", "火箭", "技术", "Rocket", "Rocket", "rocket", "发射,航天", "launch,space"),
    ("LightBulb", "灯泡", "创意", "Light bulb", "Light bulb", "lightbulb", "灵感,点子", "idea,inspiration"),
    ("Cloud", "云朵", "自然", "Cloud", "Cloud", "cloud", "天气,云", "weather"),
    ("Sun", "太阳", "自然", "Sun", "Sun", "sun", "天气,白天", "weather,day"),
    ("CrescentMoon", "弯月", "自然", "Crescent moon", "Crescent moon", "moon", "夜晚,月亮", "night"),
    ("Snowflake", "雪花", "自然", "Snowflake", "Snowflake", "snowflake", "冬天,天气", "winter,weather"),
    ("DeciduousTree", "阔叶树", "自然", "Deciduous tree", "Deciduous tree", "tree", "树木,植物", "tree,plant"),
    ("EvergreenTree", "常青树", "自然", "Evergreen tree", "Evergreen tree", "tree-evergreen", "松树,植物", "pine,plant"),
    ("Leaf", "树叶", "自然", "Leaf fluttering in wind", "Leaf fluttering in wind", "leaf", "植物,叶子", "plant"),
    ("Sunflower", "向日葵", "自然", "Sunflower", "Sunflower", "flower", "花朵,植物", "flower,plant"),
    ("Mountain", "山脉", "自然", "Mountain", "Mountain", "mountains", "户外,风景", "outdoor,landscape"),
    ("Globe", "地球仪", "自然", "Globe showing americas", "Globe showing americas", "globe", "世界,地理", "world,geography"),
    ("Compass", "指南针", "出行", "Compass", "Compass", "compass", "导航,方向", "navigation,direction"),
    ("Fire", "火焰", "自然", "Fire", "Fire", "fire", "火,天气", "flame,weather"),
    ("WaterWave", "水波", "自然", "Water wave", "Water wave", "waves", "海洋,水", "ocean,water"),
    ("House", "房屋", "生活", "House", "House", "house", "家庭,住所", "home,residence"),
    ("OfficeBuilding", "办公楼", "生活", "Office building", "Office building", "building-office", "建筑,工作", "building,work"),
    ("Coffee", "咖啡", "生活", "Teacup without handle", "Teacup without handle", "coffee", "饮品,茶", "drink,tea"),
    ("RedApple", "苹果", "生活", "Red apple", "Red apple", "apple", "水果,食物", "fruit,food"),
    ("Bread", "面包", "生活", "Bread", "Bread", "bread", "食物,烘焙", "food,baking"),
    ("Pizza", "披萨", "生活", "Pizza", "Pizza", "pizza", "食物,晚餐", "food,dinner"),
    ("BirthdayCake", "生日蛋糕", "生活", "Birthday cake", "Birthday cake", "cake", "生日,甜点", "birthday,dessert"),
    ("Backpack", "背包", "生活", "Backpack", "Backpack", "backpack", "旅行,书包", "travel,schoolbag"),
    ("Handbag", "手提包", "生活", "Handbag", "Handbag", "handbag", "包,配饰", "bag,accessory"),
    ("WrappedGift", "礼物", "生活", "Wrapped gift", "Wrapped gift", "gift", "礼品,庆祝", "present,celebration"),
    ("MoneyBag", "钱袋", "办公", "Money bag", "Money bag", "money", "金钱,财务", "money,finance"),
    ("CreditCard", "信用卡", "办公", "Credit card", "Credit card", "credit-card", "支付,财务", "payment,finance"),
    ("Bicycle", "自行车", "出行", "Bicycle", "Bicycle", "bicycle", "骑行,交通", "cycling,transport"),
    ("Bus", "公交车", "出行", "Bus", "Bus", "bus", "交通,车辆", "transport,vehicle"),
    ("Train", "火车", "出行", "Train", "Train", "train", "铁路,交通", "rail,transport"),
    ("Airplane", "飞机", "出行", "Airplane", "Airplane", "airplane", "航空,旅行", "flight,travel"),
    ("Ship", "船", "出行", "Ship", "Ship", "boat", "航海,交通", "sailing,transport"),
    ("Basketball", "篮球", "娱乐", "Basketball", "Basketball", "basketball", "运动,球类", "sport"),
    ("SoccerBall", "足球", "娱乐", "Soccer ball", "Soccer ball", "soccer-ball", "运动,球类", "sport"),
    ("Trophy", "奖杯", "娱乐", "Trophy", "Trophy", "trophy", "奖励,竞赛", "award,competition"),
    ("SportsMedal", "奖牌", "娱乐", "Sports medal", "Sports medal", "medal", "奖励,竞赛", "award,competition"),
    ("Guitar", "吉他", "娱乐", "Guitar", "Guitar", "guitar", "音乐,乐器", "music,instrument"),
    ("ArtistPalette", "调色盘", "创意", "Artist palette", "Artist palette", "palette", "绘画,艺术", "painting,art"),
    ("Paintbrush", "画笔", "创意", "Paintbrush", "Paintbrush", "paint-brush", "绘画,艺术", "painting,art"),
    ("Scissors", "剪刀", "创意", "Scissors", "Scissors", "scissors", "剪裁,工具", "cut,tool"),
    ("PuzzlePiece", "拼图", "娱乐", "Puzzle piece", "Puzzle piece", "puzzle-piece", "游戏,拼图", "game,puzzle"),
    ("VideoGame", "游戏手柄", "娱乐", "Video game", "Video game", "game-controller", "游戏,手柄", "game,controller"),
    ("SpeechBalloon", "对话气泡", "办公", "Speech balloon", "Speech balloon", "chat-circle", "聊天,消息", "chat,message"),
    ("RedHeart", "红心", "生活", "Red heart", "Red heart", "heart", "喜爱,心形", "love,heart"),
    ("Star", "星星", "生活", "Star", "Star", "star", "收藏,评分", "favorite,rating"),
    ("Bell", "铃铛", "生活", "Bell", "Bell", "bell", "提醒,通知", "reminder,notification"),
    ("Locked", "锁", "技术", "Locked", "Locked", "lock", "安全,隐私", "security,privacy"),
    ("Key", "钥匙", "生活", "Key", "Key", "key", "开锁,访问", "unlock,access"),
    ("Shield", "盾牌", "技术", "Shield", "Shield", "shield", "保护,安全", "protection,security"),
    ("MagnifyingGlass", "放大镜", "办公", "Magnifying glass tilted left", "Magnifying glass tilted left", "magnifying-glass", "搜索,查找", "search,find"),
    ("Wrench", "扳手", "生活", "Wrench", "Wrench", "wrench", "维修,工具", "repair,tool"),
    ("Hammer", "锤子", "生活", "Hammer", "Hammer", "hammer", "维修,工具", "repair,tool"),
    ("Warning", "警告", "通用", "Warning", "Warning", "warning", "注意,提示", "caution,alert"),
    ("CheckMark", "勾选", "通用", "Check mark", "Check mark", "check", "完成,确认", "done,confirm"),
    ("Users", "多人", "生活", "Busts in silhouette", "Busts in silhouette", "users-three", "团队,人物", "team,people"),
    ("Balloon", "气球", "生活", "Balloon", "Balloon", "balloon", "派对,庆祝", "party,celebration"),
    ("Confetti", "彩纸礼花", "娱乐", "Confetti ball", "Confetti ball", "confetti", "派对,庆祝", "party,celebration"),
    ("Rainbow", "彩虹", "自然", "Rainbow", "Rainbow", "rainbow", "天气,颜色", "weather,color"),
    ("HouseWithGarden", "带花园的房屋", "生活", "House with garden", "House with garden", "house-line", "家庭,花园", "home,garden"),
    ("ShoppingCart", "购物车", "生活", "Shopping cart", "Shopping cart", "shopping-cart", "购物,商店", "shopping,store"),
    ("Receipt", "收据", "办公", "Receipt", "Receipt", "receipt", "账单,购物", "bill,shopping"),
)


PATH_TOKEN = re.compile(
    r"[MmZzLlHhVvCcSsQqTtAa]|[-+]?(?:(?:\d+\.\d*|\.\d+|\d+)(?:[eE][-+]?\d+)?)"
)
PATH_ARITY = {"M": 2, "L": 2, "H": 1, "V": 1, "C": 6, "S": 4, "Q": 4, "T": 2, "A": 7}
ROOT_ATTRS = {"xmlns", "width", "height", "viewBox", "fill", "fill-rule", "version", "preserveAspectRatio"}
PATH_ATTRS = {"d", "fill", "fill-rule"}


class UnsupportedSvg(ValueError):
    pass


class MissingSource(FileNotFoundError):
    pass


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def fetch(url: str) -> bytes:
    request = urllib.request.Request(url, headers={"User-Agent": "mochi-tree-icon-importer/1.0"})
    try:
        with urllib.request.urlopen(request, timeout=45) as response:
            return response.read()
    except urllib.error.HTTPError as error:
        if error.code == 404:
            raise MissingSource(url) from error
        raise


def local_name(tag: str) -> str:
    return tag.rsplit("}", 1)[-1]


def validate_path_data(data: str) -> None:
    tokens: list[re.Match[str]] = []
    end = 0
    for match in PATH_TOKEN.finditer(data):
        if re.sub(r"[\s,]", "", data[end:match.start()]):
            raise UnsupportedSvg("path data contains an unsupported token")
        tokens.append(match)
        end = match.end()
    if re.sub(r"[\s,]", "", data[end:]):
        raise UnsupportedSvg("path data contains an unsupported token")
    if not tokens:
        raise UnsupportedSvg("empty path data")
    if tokens[0].group(0) not in {"M", "m"}:
        raise UnsupportedSvg("path must begin with a move command")

    command: str | None = None
    count = 0

    def finish_command() -> None:
        if command is None:
            return
        arity = PATH_ARITY[command.upper()]
        if count < arity or count % arity:
            raise UnsupportedSvg(f"incomplete {command} path command")

    arc_argument = 0
    previous_end = 0
    for token_match in tokens:
        token = token_match.group(0)
        if token.isalpha():
            finish_command()
            command = token
            count = 0
            arc_argument = 0
            previous_end = token_match.end()
            if token.upper() == "Z":
                command = None
        else:
            if command is None:
                raise UnsupportedSvg("number appears outside a path command")
            value = float(token)
            if not math.isfinite(value):
                raise UnsupportedSvg("path data contains a non-finite number")
            if command.upper() == "A":
                flag_index = arc_argument % 7 in (3, 4)
                separator = data[previous_end:token_match.start()]
                if flag_index and (token not in {"0", "1"} or not separator):
                    raise UnsupportedSvg("arc flags must be separate 0 or 1 values")
                arc_argument += 1
            count += 1
            previous_end = token_match.end()
    # Arc groups after the first group reuse the same command and flag offsets.
    # The loop above validates flags in each group because argument position wraps.
    finish_command()


def normalized_fill(value: str | None) -> str:
    if value is None:
        raise UnsupportedSvg("path has no fill")
    value = value.strip()
    if value.lower() == "currentcolor":
        return "currentColor"
    if re.fullmatch(r"#[0-9a-fA-F]{6}", value):
        return value.upper()
    raise UnsupportedSvg(f"unsupported fill value: {value}")


def convert_svg(raw: bytes) -> tuple[float, list[dict[str, str]]]:
    try:
        root = ET.fromstring(raw)
    except ET.ParseError as error:
        raise UnsupportedSvg(f"invalid XML: {error}") from error
    if local_name(root.tag) != "svg":
        raise UnsupportedSvg("root element is not svg")

    unknown_root_attrs = {local_name(name) for name in root.attrib} - ROOT_ATTRS
    if unknown_root_attrs:
        raise UnsupportedSvg(f"unsupported root attributes: {', '.join(sorted(unknown_root_attrs))}")
    view_box = root.attrib.get("viewBox", "").replace(",", " ").split()
    if len(view_box) != 4:
        raise UnsupportedSvg("viewBox must contain four numbers")
    try:
        x, y, width, height = map(float, view_box)
    except ValueError as error:
        raise UnsupportedSvg("viewBox contains a non-number") from error
    if x != 0 or y != 0 or width != height or width not in (32.0, 256.0):
        raise UnsupportedSvg(f"unsupported viewBox: {' '.join(view_box)}")

    root_fill = root.attrib.get("fill")
    root_rule = root.attrib.get("fill-rule", "nonzero")
    shapes: list[dict[str, str]] = []
    for element in root:
        if local_name(element.tag) != "path":
            raise UnsupportedSvg(f"unsupported SVG element: {local_name(element.tag)}")
        unknown_attrs = {local_name(name) for name in element.attrib} - PATH_ATTRS
        if unknown_attrs:
            raise UnsupportedSvg(f"unsupported path attributes: {', '.join(sorted(unknown_attrs))}")
        if list(element):
            raise UnsupportedSvg("nested SVG content is unsupported")
        path_data = element.attrib.get("d", "")
        validate_path_data(path_data)
        fill_rule = element.attrib.get("fill-rule", root_rule).strip().lower()
        if fill_rule not in {"nonzero", "evenodd"}:
            raise UnsupportedSvg(f"unsupported fill rule: {fill_rule}")
        shapes.append({
            "d": path_data,
            "fill": normalized_fill(element.attrib.get("fill", root_fill)),
            "fillRule": fill_rule,
        })
    if not shapes:
        raise UnsupportedSvg("SVG contains no paths")
    return width, shapes


def fluent_path(folder: str) -> str:
    basename = re.sub(r"[^a-z0-9]+", "_", folder.lower()).strip("_")
    return f"assets/{folder}/Flat/{basename}_flat.svg"


def source_url(repo: str, commit: str, path: str) -> str:
    return f"https://raw.githubusercontent.com/{repo}/{commit}/{urllib.parse.quote(path, safe='/')}"


def load_icon(source: str, concept: tuple[str, ...]) -> tuple[str, dict[str, object]]:
    key, label, category, english, fluent_folder, phosphor_name, extra_zh, extra_en = concept
    if source == "fluent":
        repo, commit = FLUENT_REPO, FLUENT_COMMIT
        path = fluent_path(fluent_folder)
        style = "color"
        prefix, suffix = "Fluent", ""
        keywords_extra = [fluent_folder]
    else:
        repo, commit = PHOSPHOR_REPO, PHOSPHOR_COMMIT
        path = f"assets/fill/{phosphor_name}-fill.svg"
        style = "solid"
        prefix, suffix = "Phosphor", "Fill"
        keywords_extra = [phosphor_name]

    raw = fetch(source_url(repo, commit, path))
    view_box, shapes = convert_svg(raw)
    chinese_terms = [label, category, *filter(None, extra_zh.split(","))]
    english_terms = [english, *filter(None, extra_en.split(",")), *keywords_extra]
    keywords = list(dict.fromkeys(chinese_terms + english_terms))
    return source, {
        "id": f"{prefix}{key}{suffix}",
        "label": label,
        "labelEn": english,
        "category": category,
        "style": style,
        "viewBox": view_box,
        "shapes": shapes,
        "search_terms": keywords,
        "sourcePath": path,
        "sha256": sha256(raw),
    }


def fetch_license(repo: str, commit: str) -> tuple[str, bytes]:
    for candidate in ("LICENSE", "LICENSE.md", "LICENSE.txt"):
        try:
            return candidate, fetch(source_url(repo, commit, candidate))
        except MissingSource:
            continue
    raise RuntimeError(f"could not find a full license file in {repo}@{commit}")


def main() -> int:
    keys = [item[0] for item in CONCEPTS]
    if len(set(keys)) != len(keys):
        raise RuntimeError("duplicate concept keys in the curated catalog")

    jobs = [(source, concept) for source in ("fluent", "phosphor") for concept in CONCEPTS]
    loaded: dict[tuple[str, str], dict[str, object]] = {}
    with concurrent.futures.ThreadPoolExecutor(max_workers=16) as executor:
        pending = {executor.submit(load_icon, source, concept): (source, concept) for source, concept in jobs}
        for future in concurrent.futures.as_completed(pending):
            source, concept = pending[future]
            try:
                _, icon = future.result()
            except MissingSource as error:
                print(f"skip missing {source} {concept[0]}: {error}", file=sys.stderr)
            except UnsupportedSvg as error:
                print(f"skip unsupported {source} {concept[0]}: {error}", file=sys.stderr)
            else:
                loaded[(source, concept[0])] = icon

    fluent_icons = [loaded[("fluent", key)] for key in keys if ("fluent", key) in loaded]
    phosphor_icons = [loaded[("phosphor", key)] for key in keys if ("phosphor", key) in loaded]
    if len(fluent_icons) < MINIMUM_PER_SOURCE or len(phosphor_icons) < MINIMUM_PER_SOURCE:
        raise RuntimeError(
            f"catalog below minimum: Fluent {len(fluent_icons)}/{MINIMUM_PER_SOURCE}; "
            f"Phosphor {len(phosphor_icons)}/{MINIMUM_PER_SOURCE}. Add compatible alternatives."
        )

    fluent_license_name, fluent_license = fetch_license(FLUENT_REPO, FLUENT_COMMIT)
    phosphor_license_name, phosphor_license = fetch_license(PHOSPHOR_REPO, PHOSPHOR_COMMIT)
    licenses_dir = ASSETS / "licenses"
    fluent_license_path = "licenses/fluent-emoji-MIT.txt"
    phosphor_license_path = "licenses/phosphor-MIT.txt"
    sources = {
        "fluentEmoji": {
            "repository": f"https://github.com/{FLUENT_REPO}",
            "commit": FLUENT_COMMIT,
            "licenseSourcePath": fluent_license_name,
            "licensePath": fluent_license_path,
            "licenseSha256": sha256(fluent_license),
        },
        "phosphor": {
            "repository": f"https://github.com/{PHOSPHOR_REPO}",
            "commit": PHOSPHOR_COMMIT,
            "licenseSourcePath": phosphor_license_name,
            "licensePath": phosphor_license_path,
            "licenseSha256": sha256(phosphor_license),
        },
    }
    document = {
        "version": 1,
        "sources": sources,
        "icons": fluent_icons + phosphor_icons,
    }

    licenses_dir.mkdir(parents=True, exist_ok=True)
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    (ASSETS / fluent_license_path).write_bytes(fluent_license)
    (ASSETS / phosphor_license_path).write_bytes(phosphor_license)
    OUTPUT.write_text(json.dumps(document, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"wrote {OUTPUT.relative_to(ROOT)}: {len(fluent_icons)} Fluent + {len(phosphor_icons)} Phosphor icons")
    print(f"JSON size: {OUTPUT.stat().st_size:,} bytes")
    print(f"Fluent license source: {fluent_license_name}; sha256 {sha256(fluent_license)}")
    print(f"Phosphor license source: {phosphor_license_name}; sha256 {sha256(phosphor_license)}")
    return 0


def check_generated_catalog() -> int:
    """Validate checked-in outputs without network access."""
    if not OUTPUT.is_file():
        raise RuntimeError(f"missing generated catalog: {OUTPUT}")
    document = json.loads(OUTPUT.read_text(encoding="utf-8"))
    if document.get("version") != 1 or not isinstance(document.get("icons"), list):
        raise RuntimeError("generated catalog has an invalid version or icons array")
    icons = document["icons"]
    ids = [icon.get("id") for icon in icons]
    if len(ids) != len(set(ids)):
        raise RuntimeError("generated catalog contains duplicate IDs")
    counts = {
        "color": sum(icon.get("style") == "color" for icon in icons),
        "solid": sum(icon.get("style") == "solid" for icon in icons),
    }
    if counts["color"] < MINIMUM_PER_SOURCE or counts["solid"] < MINIMUM_PER_SOURCE:
        raise RuntimeError(f"catalog is below minimum counts: {counts}")

    expected_sources = {
        "fluentEmoji": (FLUENT_COMMIT, "licenses/fluent-emoji-MIT.txt"),
        "phosphor": (PHOSPHOR_COMMIT, "licenses/phosphor-MIT.txt"),
    }
    sources = document.get("sources", {})
    for name, (commit, license_path) in expected_sources.items():
        source = sources.get(name, {})
        if source.get("commit") != commit or source.get("licensePath") != license_path:
            raise RuntimeError(f"catalog source metadata is stale for {name}")
        license_file = ASSETS / license_path
        if not license_file.is_file() or sha256(license_file.read_bytes()) != source.get("licenseSha256"):
            raise RuntimeError(f"missing or mismatched license: {license_file}")

    for icon in icons:
        required = {"id", "label", "labelEn", "category", "style", "viewBox", "shapes", "search_terms", "sourcePath", "sha256"}
        if not required.issubset(icon):
            raise RuntimeError(f"icon is missing metadata: {icon.get('id')}")
        if icon["style"] not in {"color", "solid"} or icon["viewBox"] not in {32.0, 256.0}:
            raise RuntimeError(f"icon has an invalid style or viewBox: {icon['id']}")
        if not re.fullmatch(r"[0-9a-f]{64}", icon["sha256"]):
            raise RuntimeError(f"icon has an invalid source hash: {icon['id']}")
        if not isinstance(icon["search_terms"], list) or not icon["search_terms"]:
            raise RuntimeError(f"icon has no search terms: {icon['id']}")
        if not icon["shapes"]:
            raise RuntimeError(f"icon has no paths: {icon['id']}")
        for shape in icon["shapes"]:
            if set(shape) != {"d", "fill", "fillRule"}:
                raise RuntimeError(f"icon has an unexpected shape schema: {icon['id']}")
            validate_path_data(shape["d"])
            normalized_fill(shape["fill"])
            if shape["fillRule"] not in {"nonzero", "evenodd"}:
                raise RuntimeError(f"icon has an invalid fill rule: {icon['id']}")
            if icon["style"] == "solid" and shape["fill"] != "currentColor":
                raise RuntimeError(f"solid icon has a non-currentColor fill: {icon['id']}")

    print(f"catalog OK: {counts['color']} Fluent + {counts['solid']} Phosphor icons; offline check")
    return 0


if __name__ == "__main__":
    try:
        if sys.argv[1:] == ["--check"]:
            raise SystemExit(check_generated_catalog())
        if sys.argv[1:]:
            raise SystemExit("usage: import-tree-icons.py [--check]")
        raise SystemExit(main())
    except Exception as error:
        print(f"error: {error}", file=sys.stderr)
        raise
