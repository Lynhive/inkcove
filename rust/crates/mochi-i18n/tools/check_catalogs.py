"""Check translations without dependencies. Run from any directory."""
from pathlib import Path
import json
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
CRATES = ROOT.parent
errors = []


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            errors.append(f"Duplicate JSON key: {key}")
        result[key] = value
    return result


catalogs = {"en": {}, "zh-CN": {}}
for path in sorted((ROOT / "locales").glob("*.json")):
    locale = path.stem.rsplit(".", 1)[-1]
    if locale not in catalogs:
        errors.append(f"Unsupported catalog: {path.name}")
        continue
    entries = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_object)
    for key, value in entries.items():
        if key in catalogs[locale]:
            errors.append(f"Duplicate domain key: {locale}/{key}")
        if not re.fullmatch(r"[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+)+", key):
            errors.append(f"Invalid semantic key: {key}")
        if not isinstance(value, str) or not value.strip():
            errors.append(f"Empty or non-string translation: {locale}/{key}")
        catalogs[locale][key] = value

for locale, entries in catalogs.items():
    for key in catalogs["zh-CN"].keys() | catalogs["en"].keys():
        if key not in entries:
            errors.append(f"Missing translation: {locale}/{key}")
for key in catalogs["zh-CN"].keys() & catalogs["en"].keys():
    variables = [set(re.findall(r"%\{([^}]+)\}", catalogs[locale][key])) for locale in catalogs]
    if variables[0] != variables[1]:
        errors.append(f"Placeholder mismatch: {key}")


RAW_STRING_START = re.compile(r"(?:b|c)?r(#+)?\"")


def skip_rust_literal_or_comment(source, index):
    """Return the first index after a Rust literal/comment starting here."""
    length = len(source)
    if source.startswith("//", index):
        end = source.find("\n", index + 2)
        return length if end < 0 else end
    if source.startswith("/*", index):
        end = index + 2
        depth = 1
        while end < length and depth:
            if source.startswith("/*", end):
                depth += 1
                end += 2
            elif source.startswith("*/", end):
                depth -= 1
                end += 2
            else:
                end += 1
        return end

    raw = RAW_STRING_START.match(source, index)
    if raw:
        hashes = raw.group(1) or ""
        terminator = '"' + hashes
        end = source.find(terminator, raw.end())
        return length if end < 0 else end + len(terminator)

    prefix = 1 if source.startswith(("b\"", "c\""), index) else 0
    if index + prefix < length and source[index + prefix] == '"':
        end = index + prefix + 1
        while end < length:
            if source[end] == "\\":
                end += 2
            elif source[end] == '"':
                return end + 1
            else:
                end += 1
        return length

    # Skip character literals without mistaking Rust lifetimes such as 'static.
    if source[index] == "'":
        end = index + 1
        if end < length and source[end] == "\\":
            end += 2
        else:
            end += 1
        if end < length and source[end] == "'":
            return end + 1
    return None


def rust_matching_delimiter(source, opening):
    pairs = {"(": ")", "[": "]", "{": "}"}
    if opening >= len(source) or source[opening] not in pairs:
        return None
    stack = [pairs[source[opening]]]
    index = opening + 1
    while index < len(source):
        end = skip_rust_literal_or_comment(source, index)
        if end is not None:
            index = end
            continue
        char = source[index]
        if char in pairs:
            stack.append(pairs[char])
        elif char in ")]}":
            if not stack or char != stack[-1]:
                return None
            stack.pop()
            if not stack:
                return index
        index += 1
    return None


def split_rust_top_level(source):
    parts = []
    start = 0
    stack = []
    pairs = {"(": ")", "[": "]", "{": "}"}
    index = 0
    while index < len(source):
        end = skip_rust_literal_or_comment(source, index)
        if end is not None:
            index = end
            continue
        char = source[index]
        if char in pairs:
            stack.append(pairs[char])
        elif char in ")]}":
            if stack and char == stack[-1]:
                stack.pop()
        elif char == "," and not stack:
            part = source[start:index].strip()
            if part:
                parts.append(part)
            start = index + 1
        index += 1
    part = source[start:].strip()
    if part:
        parts.append(part)
    return parts


def mask_rust_literals_and_comments(source):
    """Mask literals/comments so call-name matching cannot see their contents."""
    masked = list(source)
    index = 0
    while index < len(source):
        end = skip_rust_literal_or_comment(source, index)
        if end is None:
            index += 1
            continue
        for offset in range(index, end):
            if source[offset] != "\n":
                masked[offset] = " "
        index = end
    return "".join(masked)


def rust_string_value(expression):
    expression = expression.strip()
    normal = re.fullmatch(r'(?:b|c)?"(?:\\.|[^"\\])*"', expression, re.S)
    if normal:
        return expression[expression.index('"') + 1:-1]
    raw = re.fullmatch(r'(?:b|c)?r(#+)?"(.*)"\1', expression, re.S)
    return raw.group(2) if raw else None


def named_message_arguments(expression):
    """Read literal key tuples from an &[...] interpolation argument."""
    expression = expression.strip()
    if expression.startswith("&"):
        expression = expression[1:].strip()
    if not expression.startswith("["):
        return None
    closing = rust_matching_delimiter(expression, 0)
    if closing is None or expression[closing + 1:].strip():
        return None

    names = set()
    for element in split_rust_top_level(expression[1:closing]):
        element = element.strip()
        if not element.startswith("("):
            return None
        tuple_end = rust_matching_delimiter(element, 0)
        if tuple_end is None or element[tuple_end + 1:].strip():
            return None
        tuple_parts = split_rust_top_level(element[1:tuple_end])
        if len(tuple_parts) < 2:
            return None
        name = rust_string_value(tuple_parts[0])
        if name is None:
            return None
        names.add(name)
    return names


TRANSLATION_CALL = re.compile(
    r"(?<![\w:])mochi_i18n\s*::\s*(message_in|text_in|message|text)\b"
    r"|(?<![\w:.])(msg|trm|tr)\b"
)


def translation_calls(source):
    """Yield literal translation keys and statically known interpolation names."""
    masked = mask_rust_literals_and_comments(source)
    for match in TRANSLATION_CALL.finditer(masked):
        function = match.group(1) or match.group(2)
        opening = match.end()
        while opening < len(masked) and masked[opening].isspace():
            opening += 1
        if opening >= len(masked) or masked[opening] != "(":
            continue
        closing = rust_matching_delimiter(source, opening)
        if closing is None:
            continue
        arguments = split_rust_top_level(source[opening + 1:closing])
        key_index = 1 if function in ("message_in", "text_in") else 0
        if len(arguments) <= key_index:
            continue
        key = rust_string_value(arguments[key_index])
        if key is None:
            continue  # Dynamic keys are covered by runtime checks.

        if function in ("message", "message_in", "msg", "trm"):
            values_index = 2 if function == "message_in" else 1
            values = named_message_arguments(arguments[values_index]) if len(arguments) > values_index else None
            if values is None:
                continue  # Dynamic argument collections cannot be checked lexically.
        else:
            values = set()
        yield match.start(), key, values


CFG_TEST_ATTR = re.compile(r"#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]")


def strip_cfg_test_items(source):
    """Blank out #[cfg(test)] items while preserving line numbers."""
    masked = mask_rust_literals_and_comments(source)
    chars = list(source)
    search_from = 0
    while True:
        match = CFG_TEST_ATTR.search(masked, search_from)
        if not match:
            break
        cursor = match.end()
        while cursor < len(masked) and masked[cursor] not in "{;":
            cursor += 1
        if cursor >= len(masked):
            end = len(masked)
        elif masked[cursor] == ";":
            end = cursor + 1
        else:
            closing = rust_matching_delimiter(source, cursor)
            end = len(masked) if closing is None else closing + 1
        for offset in range(match.start(), end):
            if chars[offset] != "\n":
                chars[offset] = " "
        search_from = end
    return "".join(chars)


def check_scanner_self_test():
    sample = r'''
        // msg("test.comment", &[("wrong", value)])
        fn example(locale: &str, value: String) {
            let _ = msg("test.outer", &[
                ("label", format!("{} {}", mochi_i18n::text("test.inner"), value)),
                ("details", vec![("one", 1), ("two", 2)]),
            ]);
            let _ = mochi_i18n::message_in(locale, "test.named", &[("name", value)]);
            let _ = mochi_i18n::text_in("en", "test.plain");
            let _ = mochi_i18n::text(dynamic_key);
        }
        #[cfg(test)]
        mod tests {
            fn t(expr: &str) -> bool { !expr.is_empty() }
            #[test]
            fn local_helper_is_not_i18n() {
                assert!(t("editorOpen"));
                assert!(t("!(editorDirty || missing)"));
            }
        }
    '''
    actual = [(key, arguments) for _, key, arguments in translation_calls(sample)]
    expected = [
        ("test.outer", {"label", "details"}),
        ("test.inner", set()),
        ("test.named", {"name"}),
        ("test.plain", set()),
    ]
    if actual != expected:
        errors.append(f"Placeholder scanner self-test failed: {actual!r}")
    stripped = strip_cfg_test_items(sample)
    if "editorOpen" in stripped or stripped.count("\n") != sample.count("\n"):
        errors.append("cfg(test) stripper self-test failed")


check_scanner_self_test()

# Covers direct calls, conventional local aliases, and static UI label tables.
direct_calls = re.compile(r'(?<![\w:])mochi_i18n\s*::\s*(?:text|message)\(\s*"([^"\n]+)"')
alias_calls = re.compile(r'(?<![\w:.])(?:trm?|msg)\(\s*"([^"\n]+)"')
tables = re.compile(
    r'"((?:ui|core|common|settings|surfaces|runtime|platform)\.[A-Za-z0-9_-]+\.[A-Za-z0-9_.-]+)"'
)
references = set()
for name in ("mochi-app", "mochi-core"):
    for path in (CRATES / name / "src").rglob("*.rs"):
        source = path.read_text(encoding="utf-8")
        source = re.sub(r"(?m)^\s*//.*$", "", source)
        non_test_source = strip_cfg_test_items(source)
        found_keys = set(
            direct_calls.findall(source)
            + alias_calls.findall(non_test_source)
            + tables.findall(source)
        )
        for key in found_keys:
            if key.endswith(".") or key.startswith(("settings.last", "settings.json")):
                continue
            references.add(key)
            if key not in catalogs["zh-CN"]:
                line = source[:source.index('"' + key + '"')].count("\n") + 1
                errors.append(f"Missing source key: {path.relative_to(CRATES)}:{line}: {key}")

        for offset, key, arguments in translation_calls(source):
            if key not in catalogs["en"] or key not in catalogs["zh-CN"]:
                continue
            references.add(key)
            placeholders = set(re.findall(r"%\{([^}]+)\}", catalogs["en"][key]))
            if arguments != placeholders:
                missing = sorted(placeholders - arguments)
                unused = sorted(arguments - placeholders)
                line = source[:offset].count("\n") + 1
                errors.append(
                    f"Message argument mismatch: {path.relative_to(CRATES)}:{line}: {key}; "
                    f"missing arguments={missing}, unused arguments={unused}"
                )


def option_label_keys(value, pointer):
    if isinstance(value, str):
        if value.startswith("settings."):
            yield pointer, value
    elif isinstance(value, dict):
        for name, child in value.items():
            yield from option_label_keys(child, f"{pointer}.{name}")
    elif isinstance(value, list):
        for index, child in enumerate(value):
            yield from option_label_keys(child, f"{pointer}[{index}]")


def setting_descriptor_keys(value, pointer="$descriptor"):
    if isinstance(value, dict):
        for name, child in value.items():
            child_pointer = f"{pointer}.{name}"
            if name in {"label", "description", "category", "unit"}:
                if isinstance(child, str) and child.startswith("settings."):
                    yield child_pointer, child
            elif name == "optionLabels":
                yield from option_label_keys(child, child_pointer)
            else:
                yield from setting_descriptor_keys(child, child_pointer)
    elif isinstance(value, list):
        for index, child in enumerate(value):
            yield from setting_descriptor_keys(child, f"{pointer}[{index}]")


descriptor_path = CRATES / "mochi-core" / "assets" / "setting-descriptors.json"
descriptor = json.loads(
    descriptor_path.read_text(encoding="utf-8"), object_pairs_hook=unique_object
)
for pointer, key in setting_descriptor_keys(descriptor):
    references.add(key)
    for locale in catalogs:
        if key not in catalogs[locale]:
            errors.append(
                f"Missing setting descriptor key: {descriptor_path.relative_to(CRATES)}:"
                f"{pointer}: {locale}/{key}"
            )

icon_path = CRATES / "mochi-app" / "assets" / "tree-icons.json"
icon_assets = json.loads(icon_path.read_text(encoding="utf-8"))["icons"]
for asset in icon_assets:
    for field in ("label", "category"):
        key = f"icons.{field}.{asset['id']}"
        references.add(key)
        for locale in catalogs:
            if key not in catalogs[locale]:
                errors.append(f"Missing icon display key: {locale}/{key}")

if errors:
    print("\n".join(errors))
    sys.exit(1)
print(f"OK: {len(catalogs['en'])} keys in each locale; {len(references)} translation references checked.")
