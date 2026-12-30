#!/usr/bin/env python3
"""
LanKe Go Pack Preprocessor & Multi-Encoding Stress Fixture Generator.

Subcommands:
  prepare               Clean, repair encodings/syntax, deduplicate archive junk,
                        convert 101books JSON -> multi-branch UTF-8 SGF, and pack
                        curated archives strictly split into open_license/ vs
                        personal_use_only/, writing REPORT.md.
  gen-encoding-fixture  Build a randomized multi-encoding + adversarial ZIP test
                        fixture + manifest JSON to verify LanKe's Rust importer
                        and automatic encoding detection end-to-end.

Stdlib-only Python 3. Never modifies files inside --src.
"""

from __future__ import annotations

import argparse
from collections import Counter
import csv
import io
import json
import math
import os
import random
import re
import sys
import time
import zipfile
from dataclasses import dataclass, field
from pathlib import Path
from typing import Dict, Iterable, List, Optional, Tuple

# ---------------------------------------------------------------------------
# Constants & path classification
# ---------------------------------------------------------------------------

JUNK_EXTS = {
    ".bak", ".db", ".xls", ".diz", ".html", ".htm", ".css", ".js", ".mjs",
    ".ts", ".py", ".pyc", ".swf", ".jar", ".mp3", ".png", ".jpg", ".jpeg",
    ".gif", ".webp", ".svg", ".eps", ".wgt", ".tex", ".pdf", ".gnos",
    ".solution", ".idx", ".pack", ".rev", ".bin", ".sample", ".toml", ".lock",
    ".yml", ".yaml", ".sh", ".cfg", ".sql",
}

QIPU_DOJO_DIRS = {
    "LaiYueXianZuo_SiHuoCiDian",
    "guanzipu",
    "XuanLan",
    "FuJingZhengYi_45",
    "WuQingYuan_DeathAndLive",
    "ZhenLong",
    "qjzm_gzb96",
    "qjzm_hzb103",
    "qjzm_jzb90",
    "qjzm_pdzb",
    "qjzm_qtzb40",
    "qjzm_szb71",
    "qjzm_zszb40",
}

QIPU_SKIP_FLYGO_DIRS = {
    "GuanZiPu_1",
    "GuanZiPu_2",
    "GuanZiPu_3",
    "XuanXuanQiJing_SGF",
    "QiJingZhongMiao",
}

QIPU_JOSEKI_DIRS = {"TaoHuaQuanYiPu", "SanZiPu"}

QIPU_CLASSROOM_DIRS = {
    "jplsmj",
    "ChangHao_17",
    "WuQingYuan_DeathAndLive",
    "JZY_DangHu_10",
    "nie-ma",
    "ZhaoZhiXun_On_IGS_10",
}

QIPU_PRO_TOP_ZIPS = {
    "lee-changho-sgf-pack-2114-games.zip": "lee_changho",
    "lee-sedol-sgf-pack-1380-games.zip": "lee_sedol",
    "shin-jinseo-sgf-pack-1028-games.zip": "shin_jinseo",
    "ke-jie-sgf-pack-933-games.zip": "ke_jie",
    "huang-longshi-sgf-pack-121-games.zip": "huang_longshi",
}

CA_ALIAS_MAP = {
    "utf8": "utf-8",
    "utf-8": "utf-8",
    "utf_8": "utf-8",
    "utf-16": "utf-16",
    "utf-16le": "utf-16-le",
    "utf-16be": "utf-16-be",
    "gb": "gb18030",
    "gb2312": "gb18030",
    "gb_2312": "gb18030",
    "gbk": "gb18030",
    "gb18030": "gb18030",
    "cp936": "gb18030",
    "big5": "big5",
    "big-5": "big5",
    "big5hkscs": "big5hkscs",
    "cp950": "big5",
    "sjis": "shift_jis",
    "shift-jis": "shift_jis",
    "shift_jis": "shift_jis",
    "cp932": "cp932",
    "ms932": "cp932",
    "euc-jp": "euc_jp",
    "euc_jp": "euc_jp",
    "euc-kr": "euc_kr",
    "euc_kr": "euc_kr",
    "cp949": "cp949",
    "uhc": "cp949",
    "ks_c_5601-1987": "cp949",
    "latin1": "windows-1252",
    "latin-1": "windows-1252",
    "iso-8859-1": "windows-1252",
    "iso8859-1": "windows-1252",
    "iso8859_1": "windows-1252",
    "windows-1252": "windows-1252",
    "cp1252": "windows-1252",
    "ascii": "ascii",
    "us-ascii": "ascii",
}

RE_SGF_TREE_START = re.compile(rb"\(\s*;")
RE_SGF_HAS_CONTENT = re.compile(
    r"(?<![A-Za-z])(?:B|W|AB|AW|Black|White|AddBlack|AddWhite|AddB|AddW)\s*\["
)


# ---------------------------------------------------------------------------
# Stats tracker
# ---------------------------------------------------------------------------

@dataclass
class PackStats:
    name: str
    tier: str       # open_license | personal_use_only
    category: str   # records | dojo | joseki | classroom
    scanned: int = 0
    kept: int = 0
    repaired_double_utf8: int = 0
    repaired_damaged_utf8: int = 0
    decoded_legacy_cjk: int = 0
    repaired_syntax: int = 0
    repaired_pl: int = 0
    split_trees: int = 0
    converted_json: int = 0
    renamed_mgt: int = 0
    skipped_junk: int = 0
    skipped_broken: int = 0
    output_zip: str = ""
    output_bytes: int = 0
    notes: List[str] = field(default_factory=list)


# ---------------------------------------------------------------------------
# ZIP & path helpers
# ---------------------------------------------------------------------------

def decode_zip_name(info: zipfile.ZipInfo) -> str:
    if info.flag_bits & 0x800:
        return info.filename
    try:
        raw = info.filename.encode("cp437")
    except UnicodeEncodeError:
        return info.filename
    try:
        return raw.decode("utf-8")
    except UnicodeDecodeError:
        return raw.decode("gb18030", errors="replace")


def is_junk_relpath(rel: str) -> bool:
    norm = rel.replace("\\", "/")
    if norm.startswith("__MACOSX/") or "/__MACOSX/" in norm:
        return True
    parts = [p for p in norm.split("/") if p]
    if not parts:
        return True
    for p in parts:
        if p == ".DS_Store" or p == "Thumbs.db" or p == ".git":
            return True
        if p.startswith("._"):
            return True
    return False


def sanitize_zip_entry(path: str) -> str:
    norm = path.replace("\\", "/").lstrip("/")
    parts = [p for p in norm.split("/") if p and p not in (".", "..")]
    return "/".join(parts) if parts else "item.sgf"


def escape_sgf(val: str) -> str:
    return val.replace("\\", "\\\\").replace("]", "\\]")


# ---------------------------------------------------------------------------
# Robust encoding detection & repair
# ---------------------------------------------------------------------------

def _cjk_char_score(text: str) -> float:
    """Score decoded text for plausible Go/CJK/Latin content."""
    if not text:
        return -1e9
    non_ascii = 0
    good = 0
    bad = 0
    for ch in text:
        cp = ord(ch)
        if cp < 128:
            continue
        non_ascii += 1
        if ch == "\ufffd":
            bad += 5
        elif 0x4E00 <= cp <= 0x9FFF:  # CJK Unified Ideographs
            good += 3
        elif 0x3000 <= cp <= 0x30FF:  # CJK punctuation + Hiragana/Katakana
            good += 3
        elif 0xFF00 <= cp <= 0xFFEF:  # Fullwidth forms
            good += 2
        elif 0xAC00 <= cp <= 0xD7AF:  # Hangul syllables
            good += 3
        elif 0x00C0 <= cp <= 0x024F:  # Latin extended
            good += 1
        elif 0x2460 <= cp <= 0x25FF or 0x2010 <= cp <= 0x203F:  # circled/quotes
            good += 2
        elif cp < 0xA0 or 0xE000 <= cp <= 0xF8FF:  # control / PUA
            bad += 3
        else:
            bad += 1
    if non_ascii == 0:
        return 0.0
    return (good - bad * 2) / non_ascii


def _count_valid_utf8_multibyte(data: bytes) -> Tuple[int, int, int]:
    """Return (valid_seq_count, valid_mb_bytes, total_non_ascii_bytes)."""
    n = len(data)
    i = 0
    seqs = 0
    valid_bytes = 0
    non_ascii = 0
    while i < n:
        b = data[i]
        if b < 0x80:
            i += 1
            continue
        non_ascii += 1
        if 0xC2 <= b <= 0xDF and i + 1 < n and 0x80 <= data[i + 1] <= 0xBF:
            seqs += 1
            valid_bytes += 2
            non_ascii += 1
            i += 2
        elif 0xE0 <= b <= 0xEF and i + 2 < n:
            b1, b2 = data[i + 1], data[i + 2]
            if 0x80 <= b1 <= 0xBF and 0x80 <= b2 <= 0xBF:
                if (b == 0xE0 and b1 < 0xA0) or (b == 0xED and b1 >= 0xA0):
                    i += 1
                    continue
                seqs += 1
                valid_bytes += 3
                non_ascii += 2
                i += 3
            else:
                i += 1
        elif 0xF0 <= b <= 0xF4 and i + 3 < n:
            b1, b2, b3 = data[i + 1], data[i + 2], data[i + 3]
            if (
                0x80 <= b1 <= 0xBF
                and 0x80 <= b2 <= 0xBF
                and 0x80 <= b3 <= 0xBF
                and not (b == 0xF0 and b1 < 0x90)
                and not (b == 0xF4 and b1 >= 0x90)
            ):
                seqs += 1
                valid_bytes += 4
                non_ascii += 3
                i += 4
            else:
                i += 1
        else:
            i += 1
    return seqs, valid_bytes, non_ascii


def _count_cp1252_damaged_utf8(data: bytes) -> Tuple[int, int]:
    """Count unmistakable CP1252-damaged UTF-8 sequences where bytes in
    {0x81, 0x8D, 0x8F, 0x90, 0x9D} were turned into '?' (0x3F).
    """
    n = len(data)
    i = 0
    dmg_seqs = 0
    dmg_bytes = 0
    while i < n:
        b = data[i]
        if b < 0x80:
            i += 1
            continue
        if 0xC2 <= b <= 0xDF and i + 1 < n:
            b1 = data[i + 1]
            if 0x80 <= b1 <= 0xBF:
                i += 2
                continue
            if b1 == 0x3F:
                dmg_seqs += 1
                dmg_bytes += 2
                i += 2
                continue
        elif 0xE0 <= b <= 0xEF and i + 2 < n:
            b1, b2 = data[i + 1], data[i + 2]
            if (
                0x80 <= b1 <= 0xBF
                and 0x80 <= b2 <= 0xBF
                and not (b == 0xE0 and b1 < 0xA0)
                and not (b == 0xED and b1 >= 0xA0)
            ):
                i += 3
                continue
            if (
                (b1 == 0x3F or b2 == 0x3F)
                and (b1 == 0x3F or 0x80 <= b1 <= 0xBF)
                and (b2 == 0x3F or 0x80 <= b2 <= 0xBF)
                and _valid_3byte_cands(b, b1, b2)
            ):
                dmg_seqs += 1
                dmg_bytes += 3 if (b1 == 0x3F and b2 == 0x3F) else 2
                i += 3
                continue
        elif 0xF0 <= b <= 0xF4 and i + 3 < n:
            b1, b2, b3 = data[i + 1], data[i + 2], data[i + 3]
            if (
                0x80 <= b1 <= 0xBF
                and 0x80 <= b2 <= 0xBF
                and 0x80 <= b3 <= 0xBF
                and not (b == 0xF0 and b1 < 0x90)
                and not (b == 0xF4 and b1 >= 0x90)
            ):
                i += 4
                continue
        i += 1
    return dmg_seqs, dmg_bytes


def find_root_ca_label(data: bytes) -> Optional[str]:
    """Scan root node bytes (skipping [...] values) for CA[...]."""
    n = len(data)
    i = 0
    # Advance to first (;
    m = RE_SGF_TREE_START.search(data[: min(n, 4096)])
    if m:
        i = m.end()
    in_value = False
    while i < n and i < 16384:
        b = data[i]
        if in_value:
            if b == 0x5C:  # backslash escape
                i += 2
                continue
            if b == 0x5D:  # ]
                in_value = False
            i += 1
            continue
        if b == 0x3B or b == 0x28 or b == 0x29:  # ; ( ) ends root node
            break
        if b == 0x5B:  # [
            j = i
            while j > 0 and data[j - 1] in b" \t\r\n":
                j -= 1
            k = j
            while k > 0 and (65 <= data[k - 1] <= 90 or 97 <= data[k - 1] <= 122):
                k -= 1
            ident = data[k:j].upper()
            v = i + 1
            while v < n:
                if data[v] == 0x5C:
                    v += 2
                    continue
                if data[v] == 0x5D:
                    break
                v += 1
            if ident == b"CA" and v < n:
                try:
                    return data[i + 1 : v].decode("ascii").strip()
                except UnicodeDecodeError:
                    return None
            i = v + 1
            continue
        i += 1
    return None


_CP1252_EXTRA = {
    "\u20ac": 0x80, "\u201a": 0x82, "\u0192": 0x83, "\u201e": 0x84, "\u2026": 0x85,
    "\u2020": 0x86, "\u2021": 0x87, "\u02c6": 0x88, "\u2030": 0x89, "\u0160": 0x8a,
    "\u2039": 0x8b, "\u0152": 0x8c, "\u017d": 0x8e, "\u2018": 0x91, "\u2019": 0x92,
    "\u201c": 0x93, "\u201d": 0x94, "\u2022": 0x95, "\u2013": 0x96, "\u2014": 0x97,
    "\u02dc": 0x98, "\u2122": 0x99, "\u0161": 0x9a, "\u203a": 0x9b, "\u0153": 0x9c,
    "\u017e": 0x9e, "\u0178": 0x9f,
}


def _cp1252_or_latin1_byte(ch: str) -> Optional[int]:
    cp = ord(ch)
    if cp <= 0xFF:
        return cp
    return _CP1252_EXTRA.get(ch)


def try_repair_double_utf8(text: str) -> Tuple[str, bool]:
    """Repair UTF-8 bytes erroneously decoded as Latin-1 or Windows-1252 and re-encoded as UTF-8."""
    has_pair = False
    for i in range(len(text) - 1):
        a = _cp1252_or_latin1_byte(text[i])
        b = _cp1252_or_latin1_byte(text[i + 1])
        if a is not None and b is not None and 0xC2 <= a <= 0xF4 and 0x80 <= b <= 0xBF:
            has_pair = True
            break
    if not has_pair:
        return text, False
    repaired_chunks: List[str] = []
    changed = False
    i = 0
    n = len(text)
    while i < n:
        b0 = _cp1252_or_latin1_byte(text[i])
        if b0 is None or b0 < 0x80:
            repaired_chunks.append(text[i])
            i += 1
            continue
        j = i
        raw = bytearray()
        while j < n:
            bj = _cp1252_or_latin1_byte(text[j])
            if bj is None:
                break
            raw.append(bj)
            j += 1
        try:
            dec = bytes(raw).decode("utf-8")
            if any(
                0x2000 <= ord(c) <= 0x9FFF
                or 0xAC00 <= ord(c) <= 0xD7AF
                or 0xFF00 <= ord(c) <= 0xFFEF
                for c in dec
            ):
                repaired_chunks.append(dec)
                changed = True
            else:
                repaired_chunks.append(text[i:j])
        except UnicodeDecodeError:
            repaired_chunks.append(text[i:j])
        i = j
    if changed:
        return "".join(repaired_chunks), True
    return text, False


_CP1252_UNDEF = (0x81, 0x8D, 0x8F, 0x90, 0x9D)

_CURATED_GO_PHRASES: List[str] = [
    # High-frequency FoxWQ / pro handles & damaged names
    "绝艺指导B", "绝艺指导C", "绝艺指导A", "绝艺指导D", "绝艺指导棋", "绝艺指导", "绝艺",
    "王元均", "陳威廷", "陈威廷", "楊博崴", "杨博崴", "潘文君", "夏文君",
    "单身情歌", "白胡子老道", "隐忍黑衣人", "七杀", "我是小秋语", "柯洁",
    "吴楷", "秋天的老虎", "时间管理", "永恒的荣耀", "娱乐版围棋", "古力",
    "杨鼎新", "李赫", "李维清", "李轩豪", "李钦诚", "唐韦星", "下手要狠",
    "勝負師", "胜负师", "江维杰", "才露尖尖角", "周睿羊", "杜阳",
    "龍星無敵", "龙星无敌", "疯癫闪电", "瘋狂閃電", "疯狂闪电", "传说的小木木",
    "醉卧江东", "秋日私语", "小木木", "白胡子", "黑衣人", "妙萱", "妙手", "妙花",
    "协鑫集成", "瘋狂閃現", "疯狂闪现", "曾经年少", "田园思思", "大姐姐",
    "柁嘉熹", "古灵益", "胡子豪", "藤泽里菜", "李翔宇", "曹又尹", "朱骏寰",
    "김지석", "이세돌", "변상일", "박영훈", "강동윤", "멜로디스",
    "俩大海归来", "多远的未来", "自私基因", "孔子和老子", "横刀向我笑",
    "专研野狐", "我想静静了", "鹏城小霸王", "鹿城小霸王", "大白菜", "小虎18",
    "野狐职业", "野狐围棋", "野狐", "职业棋手精英赛", "职业棋手", "利民杯",
    "女子棋圣战", "棋圣战", "围甲联赛", "半决赛", "双败淘汰", "星锐战",
    # Common Go & commentary words / phrases
    "围棋TV网", "围棋TV", "挑战你", "我来挑战", "农民挑战", "紧张计算",
    "星锐战第", "双败淘汰赛", "业余棋手", "围棋", "职业", "业余",
    "棋圣", "名人", "天元", "王座", "十段", "本因坊", "棋王",
    "春兰杯", "应氏杯", "三星杯", "梦百合", "农心杯", "百灵杯", "新奥杯", "阿含桐山杯",
    "天元战", "名人战", "围甲", "女子围甲", "少儿围棋", "精英赛",
    "其实", "真的", "确实", "已经", "不可", "可以", "变化", "只能", "应该", "所以",
    "问题", "简单", "开始", "结果", "没有", "比较", "明显", "局面", "形势", "地方",
    "机会", "这里", "这样", "这个", "那个", "为什么", "但是", "如果", "还是", "觉得",
    "感觉", "可能", "一下", "一点", "一般", "一直", "一样", "之后", "之前", "以为",
    "因为", "现在", "时候", "的话", "不是", "不会", "不能", "只是", "不过", "而且",
    "或者", "还有", "并且", "那么", "这么", "怎么", "什么", "自己", "对方", "黑棋",
    "白棋", "黑子", "白子", "里面", "外面", "上面", "下面", "左上角", "右上角",
    "左下角", "右下角", "左边", "右边", "上边", "下边", "中间", "中央", "死棋",
    "活棋", "死活", "定式", "布局", "官子", "中盘", "先手", "后手", "笑话", "讲棋",
    "讲解", "老师", "大棋", "大战", "带走", "农民", "实在", "少的", "可怜", "会填",
    "填劫", "还摆", "来摆", "能带", "有点", "一些", "那里", "大家", "知道", "明白",
    "发现", "处理", "厉害", "不错", "太大", "太小", "太狠", "亏了", "赚了", "崩了",
    "凉了", "赢了", "输了", "好棋", "恶手", "缓手", "俗手", "过分", "无理", "紧气",
    "眼位", "味道", "厚薄", "效率", "平衡", "实空", "实地", "外势", "模样", "劫材",
    "劫争", "收官", "半目", "一目", "两目", "小目", "星位", "三三", "高目", "目外",
    "对杀", "屠龙", "治孤", "打入", "侵消", "腾挪", "弃子", "转换", "定型", "脱先",
    "手筋", "还欠", "欠个", "可能", "工匠精神", "黑棋有", "白棋还", "前辈讲解",
    "真有", "真的", "先手", "掉", "粘、", "扳、", "虎、", "、粘", "、虎",
]


def _char_encoding_prior(ch: str) -> float:
    cp = ord(ch)
    if cp < 128:
        return 0.0
    if ch in "、。，！？：「」『』【】（）…—·；：":
        return 2.5
    if 0xAC00 <= cp <= 0xD7AF or 0x3040 <= cp <= 0x30FF:
        return 3.0
    try:
        ch.encode("gb2312")
        return 4.0
    except UnicodeEncodeError:
        pass
    try:
        ch.encode("big5")
        return 2.0
    except UnicodeEncodeError:
        pass
    if 0x4E00 <= cp <= 0x9FFF:
        return -1.5
    return -3.0


class CjkLanguageModel:
    """Lightweight stdlib-only CJK unigram/bigram/phrase LM for repairing
    Windows-1252-corrupted UTF-8 bytes ({0x81, 0x8D, 0x8F, 0x90, 0x9D} -> '?').
    """

    def __init__(self) -> None:
        self.uni: Counter[str] = Counter()
        self.bi: Counter[str] = Counter()
        self.phrases: Dict[str, int] = {}
        self.phrases_by_len: Dict[int, List[str]] = {}
        self._finalized = False
        self._char_prior_cache: Dict[str, float] = {}

    def add_text(self, text: str, weight: int = 1) -> None:
        if not text:
            return
        prev = ""
        for ch in text:
            if ord(ch) >= 128 or ch.isalnum():
                self.uni[ch] += weight
                if prev:
                    self.bi[prev + ch] += weight
                prev = ch
            else:
                prev = ""

    def add_phrase(self, phrase: str, weight: int = 50) -> None:
        s = phrase.strip()
        if len(s) < 2 or len(s) > 12 or "\ufffd" in s or "?" in s:
            return
        if not any(ord(c) >= 128 for c in s):
            return
        self.phrases[s] = self.phrases.get(s, 0) + weight
        self.add_text(s, weight=max(2, weight // 10))
        self._finalized = False

    def seed_defaults(self, repo_root: Optional[Path] = None) -> None:
        for ph in _CURATED_GO_PHRASES:
            self.add_phrase(ph, weight=120)
        if repo_root is None:
            repo_root = Path(__file__).resolve().parent.parent
        sp = repo_root / "crates" / "kata-db" / "src" / "seed_players.rs"
        if sp.is_file():
            try:
                content = sp.read_text(encoding="utf-8", errors="ignore")
                for m in re.finditer(r'"([^"\\]{2,12})"', content):
                    s = m.group(1)
                    if any(0x4E00 <= ord(c) <= 0x9FFF or 0xAC00 <= ord(c) <= 0xD7AF for c in s):
                        self.add_phrase(s, weight=200)
            except OSError:
                pass

    def train_from_directory(self, dir_path: Path, max_files: int = 12000) -> None:
        if not dir_path.is_dir():
            return
        prop_re = re.compile(rb"(?:PB|PW|GN|EV)\[([^\]]*)\]")
        cjk_run_re = re.compile(r"[\u3000-\u30ff\u4e00-\u9fff\uac00-\ud7af\uff00-\uffef]{2,}")
        seen = 0
        for p in dir_path.rglob("*.sgf"):
            if seen >= max_files:
                break
            seen += 1
            try:
                raw = p.read_bytes()
            except OSError:
                continue
            for m in prop_re.finditer(raw):
                val = m.group(1)
                if b"?" in val:
                    continue
                try:
                    s = val.decode("utf-8").strip()
                except UnicodeDecodeError:
                    continue
                if 2 <= len(s) <= 12 and any(ord(c) >= 128 for c in s):
                    self.add_phrase(s, weight=20)
            # Also learn clean CJK unigrams/bigrams from valid UTF-8 chunks.
            for chunk in raw.split(b"?"):
                try:
                    txt = chunk.decode("utf-8", errors="ignore")
                except Exception:
                    continue
                for rm in cjk_run_re.finditer(txt):
                    self.add_text(rm.group(0), weight=1)

    def train_from_zip(self, zp: Path, max_entries: int = 8000) -> None:
        if not zp.is_file():
            return
        prop_re = re.compile(rb"(?:PB|PW|GN|EV)\[([^\]]*)\]")
        cjk_run_re = re.compile(r"[\u3000-\u30ff\u4e00-\u9fff\uac00-\ud7af\uff00-\uffef]{2,}")
        try:
            with zipfile.ZipFile(zp) as zf:
                for idx, info in enumerate(zf.infolist()):
                    if idx >= max_entries:
                        break
                    if not info.filename.lower().endswith(".sgf"):
                        continue
                    try:
                        raw = zf.read(info)
                    except Exception:
                        continue
                    if b"\xef\xbf\xbd" in raw:
                        continue
                    for m in prop_re.finditer(raw):
                        try:
                            s = m.group(1).decode("utf-8").strip()
                        except UnicodeDecodeError:
                            continue
                        if 2 <= len(s) <= 12 and any(ord(c) >= 128 for c in s):
                            self.add_phrase(s, weight=15)
                    if idx < 2000:
                        txt = raw.decode("utf-8", errors="ignore")
                        for rm in cjk_run_re.finditer(txt):
                            self.add_text(rm.group(0), weight=1)
        except Exception:
            pass

    def finalize(self) -> None:
        if self._finalized:
            return
        by_len: Dict[int, List[str]] = {}
        for ph in sorted(self.phrases.keys(), key=lambda s: (-len(s), -self.phrases[s])):
            by_len.setdefault(len(ph), []).append(ph)
        self.phrases_by_len = by_len
        self._finalized = True

    def prior(self, ch: str) -> float:
        cached = self._char_prior_cache.get(ch)
        if cached is not None:
            return cached
        val = _char_encoding_prior(ch) + 1.2 * math.log1p(self.uni.get(ch, 0))
        self._char_prior_cache[ch] = val
        return val

    def bi_score(self, a: str, b: str) -> float:
        if not a or not b:
            return 0.0
        cnt = self.bi.get(a + b, 0)
        return 2.4 * math.log1p(cnt) if cnt else 0.0

    def phrase_match_tokens(self, tokens: List[Tuple[bool, List[str]]]) -> List[Optional[str]]:
        """Greedily match highest-weight known phrases covering damaged positions."""
        self.finalize()
        n = len(tokens)
        locked: List[Optional[str]] = [None] * n
        damaged_indices = [i for i, (is_dmg, _) in enumerate(tokens) if is_dmg]
        if not damaged_indices:
            return locked

        # Precompute candidate sets for fast matching.
        cand_sets = [set(cands) for _, cands in tokens]
        max_len = min(10, n)
        # Try longest phrases first, matching only windows that overlap a damaged token.
        candidates_found: List[Tuple[float, int, str]] = []
        for plen in range(max_len, 1, -1):
            plist = self.phrases_by_len.get(plen)
            if not plist:
                continue
            for start in range(0, n - plen + 1):
                if not any(tokens[start + k][0] for k in range(plen)):
                    continue
                for ph in plist:
                    ok = True
                    for k, pch in enumerate(ph):
                        if pch not in cand_sets[start + k]:
                            ok = False
                            break
                    if ok:
                        score = 10.0 * plen + 2.0 * math.log1p(self.phrases[ph])
                        # Slight boost if fixed chars anchor the match.
                        fixed_hits = sum(1 for k in range(plen) if not tokens[start + k][0])
                        score += 6.0 * fixed_hits
                        candidates_found.append((score, start, ph))

        candidates_found.sort(key=lambda x: -x[0])
        for _score, start, ph in candidates_found:
            # Apply only where no conflicting lock exists and at least one damaged slot is unlocked.
            conflict = False
            fills_new = False
            for k, pch in enumerate(ph):
                lk = locked[start + k]
                if lk is not None and lk != pch:
                    conflict = True
                    break
                if tokens[start + k][0] and lk is None:
                    fills_new = True
            if not conflict and fills_new:
                for k, pch in enumerate(ph):
                    if tokens[start + k][0]:
                        locked[start + k] = pch
        return locked

    def restore_span(self, tokens: List[Tuple[bool, List[str]]]) -> str:
        """Restore a list of (is_damaged, candidates) tokens using phrase locking + Viterbi DP."""
        if not tokens:
            return ""
        if not any(is_dmg for is_dmg, _ in tokens):
            return "".join(cands[0] for _, cands in tokens)

        locked = self.phrase_match_tokens(tokens)
        n = len(tokens)
        eff_cands: List[List[str]] = []
        for i, (_is_dmg, cands) in enumerate(tokens):
            lk = locked[i]
            if lk is not None:
                eff_cands.append([lk])
            else:
                eff_cands.append(cands)

        # Viterbi DP over bigram transitions + character prior.
        dp: List[Dict[str, float]] = []
        back: List[Dict[str, str]] = []
        first_scores = {c: self.prior(c) for c in eff_cands[0]}
        dp.append(first_scores)
        back.append({})
        for i in range(1, n):
            cur_dp: Dict[str, float] = {}
            cur_back: Dict[str, str] = {}
            prev_dp = dp[i - 1]
            for c in eff_cands[i]:
                pr = self.prior(c)
                best_sc = -1e18
                best_pc = eff_cands[i - 1][0]
                for pc, psc in prev_dp.items():
                    sc = psc + pr + self.bi_score(pc, c)
                    if sc > best_sc:
                        best_sc = sc
                        best_pc = pc
                cur_dp[c] = best_sc
                cur_back[c] = best_pc
            dp.append(cur_dp)
            back.append(cur_back)

        last_ch = max(dp[-1].items(), key=lambda kv: kv[1])[0]
        out = [last_ch]
        for i in range(n - 1, 0, -1):
            last_ch = back[i][last_ch]
            out.append(last_ch)
        out.reverse()
        return "".join(out)


_DEFAULT_LM: Optional[CjkLanguageModel] = None


def _get_default_lm() -> CjkLanguageModel:
    global _DEFAULT_LM
    if _DEFAULT_LM is None:
        lm = CjkLanguageModel()
        lm.seed_defaults()
        lm.finalize()
        _DEFAULT_LM = lm
    return _DEFAULT_LM


def _valid_3byte_cands(b0: int, b1: int, b2: int) -> List[str]:
    c1s = _CP1252_UNDEF if b1 == 0x3F else (b1,)
    c2s = _CP1252_UNDEF if b2 == 0x3F else (b2,)
    out: List[str] = []
    for c1 in c1s:
        if not (0x80 <= c1 <= 0xBF):
            continue
        if (b0 == 0xE0 and c1 < 0xA0) or (b0 == 0xED and c1 >= 0xA0):
            continue
        for c2 in c2s:
            if not (0x80 <= c2 <= 0xBF):
                continue
            try:
                ch = bytes([b0, c1, c2]).decode("utf-8")
                out.append(ch)
            except UnicodeDecodeError:
                pass
    return out


def _valid_2byte_cands(b0: int, b1: int) -> List[str]:
    c1s = _CP1252_UNDEF if b1 == 0x3F else (b1,)
    out: List[str] = []
    for c1 in c1s:
        if 0x80 <= c1 <= 0xBF:
            try:
                out.append(bytes([b0, c1]).decode("utf-8"))
            except UnicodeDecodeError:
                pass
    return out


def repair_cp1252_damaged_utf8(data: bytes, lm: Optional[CjkLanguageModel] = None) -> str:
    """Restore CP1252-damaged UTF-8 bytes ({0x81, 0x8D, 0x8F, 0x90, 0x9D} -> '?')
    without ever altering legitimate ASCII '?' or valid UTF-8 characters.
    """
    if lm is None:
        lm = _get_default_lm()
    n = len(data)
    i = 0
    chunks: List[str] = []
    span: List[Tuple[bool, List[str]]] = []

    def flush_span() -> None:
        if span:
            chunks.append(lm.restore_span(span))
            span.clear()

    def is_delim_ascii(b: int) -> bool:
        return b in (0x5B, 0x5D, 0x3B, 0x28, 0x29, 0x0A, 0x0D, 0x09, 0x20, 0x2F, 0x5C, 0x2C, 0x3A)

    while i < n:
        b = data[i]
        if b < 0x80:
            if is_delim_ascii(b):
                flush_span()
                chunks.append(chr(b))
            else:
                span.append((False, [chr(b)]))
            i += 1
            continue
        if 0xC2 <= b <= 0xDF and i + 1 < n:
            b1 = data[i + 1]
            if 0x80 <= b1 <= 0xBF:
                span.append((False, [data[i : i + 2].decode("utf-8")]))
                i += 2
                continue
            if b1 == 0x3F:
                cands = _valid_2byte_cands(b, b1)
                if cands:
                    span.append((True, cands))
                    i += 2
                    continue
        elif 0xE0 <= b <= 0xEF and i + 2 < n:
            b1, b2 = data[i + 1], data[i + 2]
            if (
                0x80 <= b1 <= 0xBF
                and 0x80 <= b2 <= 0xBF
                and not (b == 0xE0 and b1 < 0xA0)
                and not (b == 0xED and b1 >= 0xA0)
            ):
                span.append((False, [data[i : i + 3].decode("utf-8")]))
                i += 3
                continue
            if (b1 == 0x3F or b2 == 0x3F) and (b1 == 0x3F or 0x80 <= b1 <= 0xBF) and (b2 == 0x3F or 0x80 <= b2 <= 0xBF):
                cands = _valid_3byte_cands(b, b1, b2)
                if cands:
                    span.append((True, cands))
                    i += 3
                    continue
        elif 0xF0 <= b <= 0xF4 and i + 3 < n:
            b1, b2, b3 = data[i + 1], data[i + 2], data[i + 3]
            if (
                0x80 <= b1 <= 0xBF
                and 0x80 <= b2 <= 0xBF
                and 0x80 <= b3 <= 0xBF
                and not (b == 0xF0 and b1 < 0x90)
                and not (b == 0xF4 and b1 >= 0x90)
            ):
                span.append((False, [data[i : i + 4].decode("utf-8")]))
                i += 4
                continue
        # Stray invalid byte (unrecoverable)
        flush_span()
        i += 1
    flush_span()
    return "".join(chunks)


def decode_bytes_robust(data: bytes, lm: Optional[CjkLanguageModel] = None) -> Tuple[str, str]:
    """
    Decode raw bytes into UTF-8 text.
    Returns (text, repair_tag) where repair_tag is one of:
      'ascii', 'utf8', 'bom', 'double_utf8', 'damaged_utf8',
      'ca:<enc>', 'legacy:<enc>', 'fallback:<enc>'
    """
    if not data:
        return "", "ascii"
    # 1. BOM
    if data.startswith(b"\xef\xbb\xbf"):
        return data[3:].decode("utf-8", errors="replace"), "bom"
    if data.startswith(b"\xff\xfe"):
        return data[2:].decode("utf-16-le", errors="replace"), "bom"
    if data.startswith(b"\xfe\xff"):
        return data[2:].decode("utf-16-be", errors="replace"), "bom"

    # Fast pure-ASCII path
    if data.isascii():
        return data.decode("ascii"), "ascii"

    # 2. Strict UTF-8 (+ double-UTF-8 repair)
    try:
        text = data.decode("utf-8")
        if text.startswith("\ufeff"):
            text = text[1:]
        fixed, was_double = try_repair_double_utf8(text)
        return (fixed, "double_utf8") if was_double else (text, "utf8")
    except UnicodeDecodeError:
        pass

    # 3. Full-root CA[...] (ignore latin-1/windows-1252 when CJK bytes look plausible)
    ca_raw = find_root_ca_label(data)
    ca_norm = CA_ALIAS_MAP.get(ca_raw.lower()) if ca_raw else None
    if ca_norm and ca_norm not in ("ascii", "utf-8", "windows-1252"):
        try:
            text = data.decode(ca_norm)
            return text, f"ca:{ca_norm}"
        except (LookupError, UnicodeDecodeError):
            pass

    # 4. Damaged UTF-8 rescue (foxwq CP1252-corrupted UTF-8 where 0x81..0x9D became '?')
    seqs, valid_mb_bytes, non_ascii = _count_valid_utf8_multibyte(data)
    dmg_seqs, dmg_non_ascii = _count_cp1252_damaged_utf8(data)
    if non_ascii > 0 and (
        (dmg_seqs >= 1 and (valid_mb_bytes + dmg_non_ascii) / non_ascii >= 0.72)
        or (seqs >= 4 and (valid_mb_bytes / non_ascii) >= 0.72)
    ):
        text = repair_cp1252_damaged_utf8(data, lm=lm)
        return text, "damaged_utf8"

    # 5. Candidate CJK scoring (prefer clean zero-error decode with real CJK glyphs)
    best_enc = None
    best_score = -1e9
    best_text = None
    for enc in ("gb18030", "shift_jis", "big5", "cp949"):
        try:
            dec = data.decode(enc)
        except UnicodeDecodeError:
            continue
        sc = _cjk_char_score(dec)
        # Small preference for gb18030 on ties since Chinese packs dominate
        if enc == "gb18030":
            sc += 0.05
        if sc > best_score:
            best_score = sc
            best_enc = enc
            best_text = dec

    if best_text is not None and best_score >= 1.0:
        return best_text, f"legacy:{best_enc}"

    # If CA declared windows-1252 and no strong CJK decode won, honor windows-1252
    if ca_norm == "windows-1252":
        return data.decode("windows-1252", errors="replace"), "ca:windows-1252"

    # Small Latin-1 check vs lossy CJK
    if best_text is not None and best_score >= 0.0:
        return best_text, f"legacy:{best_enc}"

    w1252 = data.decode("windows-1252", errors="replace")
    if _cjk_char_score(w1252) >= 0.5:
        return w1252, "legacy:windows-1252"

    return data.decode("gb18030", errors="replace"), "fallback:gb18030"


# ---------------------------------------------------------------------------
# SGF syntax repair, splitting, CA[UTF-8] injection
# ---------------------------------------------------------------------------

def _find_sgf_trees_spans(text: str) -> List[Tuple[int, int, bool]]:
    """
    Find top-level SGF trees starting at `(;` (skipping prose parens like `(see ...)`).
    Returns list of (start_idx, end_idx_exclusive, needed_eof_close).
    """
    n = len(text)
    spans: List[Tuple[int, int, bool]] = []
    i = 0
    while i < n:
        ch = text[i]
        if ch != "(":
            i += 1
            continue
        j = i + 1
        while j < n and text[j] in " \t\r\n":
            j += 1
        if j >= n or text[j] != ";":
            i += 1
            continue
        # Found a tree start at i
        depth = 1
        in_value = False
        k = j
        closed = False
        while k < n:
            c = text[k]
            if in_value:
                if c == "\\":
                    k += 2
                    continue
                if c == "]":
                    in_value = False
                k += 1
                continue
            if c == "[":
                in_value = True
            elif c == "(":
                depth += 1
            elif c == ")":
                depth -= 1
                if depth == 0:
                    spans.append((i, k + 1, False))
                    i = k + 1
                    closed = True
                    break
            k += 1
        if not closed:
            spans.append((i, n, True))
            break
    return spans


def normalize_root_ca_and_pl(tree_text: str) -> Tuple[str, bool, bool]:
    """Ensure CA[UTF-8] in root node and normalize PL[1]/PL[2] -> PL[B]/PL[W]."""
    pl_changed = False

    def _pl_repl(m: re.Match) -> str:
        nonlocal pl_changed
        pl_changed = True
        return f"PL[{'B' if m.group(1) == '1' else 'W'}]"

    # Only touch PL[1]/PL[2] outside [...] values — scan root node carefully
    n = len(tree_text)
    i = 0
    while i < n and tree_text[i] != ";":
        i += 1
    if i >= n:
        return tree_text, False, False

    root_start = i + 1
    in_value = False
    pos = root_start
    ca_span: Optional[Tuple[int, int]] = None
    pl_edits: List[Tuple[int, int, str]] = []
    root_end = n
    while pos < n:
        c = tree_text[pos]
        if in_value:
            if c == "\\":
                pos += 2
                continue
            if c == "]":
                in_value = False
            pos += 1
            continue
        if c in ";()":
            root_end = pos
            break
        if c == "[":
            j = pos
            while j > root_start and tree_text[j - 1] in " \t\r\n":
                j -= 1
            k = j
            while k > root_start and tree_text[k - 1].isascii() and tree_text[k - 1].isalpha():
                k -= 1
            ident = tree_text[k:j].upper()
            v = pos + 1
            while v < n:
                if tree_text[v] == "\\":
                    v += 2
                    continue
                if tree_text[v] == "]":
                    break
                v += 1
            if v >= n:
                break
            val = tree_text[pos + 1 : v].strip()
            if ident == "CA":
                ca_span = (k, v + 1)
            elif ident == "PL" and val in ("1", "2"):
                pl_edits.append((k, v + 1, "PL[B]" if val == "1" else "PL[W]"))
                pl_changed = True
            pos = v + 1
            continue
        pos += 1

    edits = list(pl_edits)
    syntax_fixed = False
    if ca_span is not None:
        old = tree_text[ca_span[0] : ca_span[1]]
        if old != "CA[UTF-8]":
            edits.append((ca_span[0], ca_span[1], "CA[UTF-8]"))
    else:
        edits.append((root_start, root_start, "CA[UTF-8]"))

    edits.sort(key=lambda e: e[0], reverse=True)
    out = tree_text
    for s, e, rep in edits:
        out = out[:s] + rep + out[e:]
    return out, syntax_fixed, pl_changed


def repair_and_split_sgf(text: str) -> Tuple[List[str], bool, bool, bool]:
    """
    Return (trees, repaired_syntax, repaired_pl, was_split).
    Each returned tree is guaranteed to start with `(;` and end with `)` and have CA[UTF-8].
    """
    stripped = text.strip()
    if not stripped:
        return [], False, False, False

    repaired_syntax = False
    # Fix missing outer '(' (e.g. foxwq Pro/9p/ starting with ';GM[1]...')
    if stripped.startswith(";"):
        stripped = "(" + stripped + ")"
        repaired_syntax = True
    # Fix '(SZ[19]...' missing ';' after '('
    elif stripped.startswith("(") and not RE_SGF_TREE_START.match(stripped[:16].encode("utf-8", "ignore")):
        if re.match(r"^\(\s*[A-Z]{1,3}\[", stripped):
            idx = stripped.index("(")
            stripped = stripped[: idx + 1] + ";" + stripped[idx + 1 :]
            repaired_syntax = True

    spans = _find_sgf_trees_spans(stripped)
    if not spans:
        return [], False, False, False

    # Check if prose preamble was stripped
    first_start = spans[0][0]
    if stripped[:first_start].strip():
        repaired_syntax = True

    trees: List[str] = []
    any_pl = False
    for s, e, needed_close in spans:
        chunk = stripped[s:e].strip()
        if needed_close:
            # Close any unclosed brackets/parens safely
            open_parens = 0
            in_val = False
            i = 0
            while i < len(chunk):
                c = chunk[i]
                if in_val:
                    if c == "\\":
                        i += 2
                        continue
                    if c == "]":
                        in_val = False
                else:
                    if c == "[":
                        in_val = True
                    elif c == "(":
                        open_parens += 1
                    elif c == ")":
                        open_parens = max(0, open_parens - 1)
                i += 1
            if in_val:
                chunk += "]"
            if open_parens > 0:
                chunk += ")" * open_parens
            repaired_syntax = True

        if not RE_SGF_HAS_CONTENT.search(chunk):
            continue

        norm, _, pl_chg = normalize_root_ca_and_pl(chunk)
        if pl_chg:
            any_pl = True
        trees.append(norm)

    return trees, repaired_syntax, any_pl, len(trees) > 1


def split_outer_variations_to_sgfs(text: str) -> List[str]:
    """
    Split a wrapper SGF `(;root props (;child1 ...)(;child2 ...))` such as
    cho-encyclopedia/lee-chang-ho.sgf into individual problem SGFs.
    """
    stripped = text.strip()
    m = RE_SGF_TREE_START.match(stripped[:64].encode("utf-8", "ignore"))
    if not m:
        return []
    # Walk root props, extract SZ
    sz_m = re.search(r"SZ\[(\d+)\]", stripped[:200])
    sz = sz_m.group(1) if sz_m else "19"

    out: List[str] = []
    n = len(stripped)
    i = stripped.index("(") + 1
    in_val = False
    while i < n:
        c = stripped[i]
        if in_val:
            if c == "\\":
                i += 2
                continue
            if c == "]":
                in_val = False
            i += 1
            continue
        if c == "[":
            in_val = True
            i += 1
            continue
        if c == "(":
            depth = 1
            start = i
            k = i + 1
            iv = False
            while k < n and depth > 0:
                ck = stripped[k]
                if iv:
                    if ck == "\\":
                        k += 2
                        continue
                    if ck == "]":
                        iv = False
                else:
                    if ck == "[":
                        iv = True
                    elif ck == "(":
                        depth += 1
                    elif ck == ")":
                        depth -= 1
                k += 1
            if depth == 0:
                child = stripped[start:k].strip()
                if child.startswith("(;") and RE_SGF_HAS_CONTENT.search(child):
                    prefix = f"(;GM[1]FF[4]CA[UTF-8]SZ[{sz}]"
                    if not re.search(r"(?<![A-Za-z])SZ\[", child[:200]):
                        child = prefix + child[2:]
                    else:
                        child, _, _ = normalize_root_ca_and_pl(child)
                    out.append(child)
            i = k
            continue
        if c == ")":
            break
        i += 1
    return out


# ---------------------------------------------------------------------------
# 101books JSON -> multi-branch UTF-8 SGF converter
# ---------------------------------------------------------------------------

def convert_101books_json(data: bytes) -> Optional[str]:
    try:
        d = json.loads(data.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError):
        return None
    if not isinstance(d, dict):
        return None
    lu = d.get("lu") or 19
    try:
        lu = int(lu)
    except (TypeError, ValueError):
        lu = 19
    if not (3 <= lu <= 25):
        lu = 19

    prepos = d.get("prepos") or [[], []]
    black_stones = [p for p in (prepos[0] if len(prepos) > 0 else []) if isinstance(p, str) and len(p) == 2]
    white_stones = [p for p in (prepos[1] if len(prepos) > 1 else []) if isinstance(p, str) and len(p) == 2]
    if not black_stones and not white_stones:
        return None

    blackfirst = bool(d.get("blackfirst", True))
    qtype = str(d.get("qtypename") or "").strip()
    level = str(d.get("levelname") or "").strip()
    title = str(d.get("name") or d.get("title") or "").strip()
    qid = d.get("id") or d.get("publicid") or ""
    if not title:
        title = " ".join(x for x in (qtype, level, f"#{qid}" if qid else "") if x)

    parts = [f"(;GM[1]FF[4]CA[UTF-8]SZ[{lu}]PL[{'B' if blackfirst else 'W'}]"]
    if title:
        parts.append(f"GN[{escape_sgf(title)}]")
    meta_bits = [x for x in (qtype, level) if x]
    desc = str(d.get("desc") or "").strip()
    if desc:
        meta_bits.append(desc)
    if meta_bits:
        parts.append(f"GC[{escape_sgf(' | '.join(meta_bits))}]")
    if black_stones:
        parts.append("AB" + "".join(f"[{p}]" for p in black_stones))
    if white_stones:
        parts.append("AW" + "".join(f"[{p}]" for p in white_stones))

    andata = d.get("andata")
    if isinstance(andata, dict) and "0" in andata:
        visited = set()

        def _sort_key(nid: int) -> Tuple[int, int]:
            nd = andata.get(str(nid)) or {}
            o = int(nd.get("o") or 0)
            c = int(nd.get("c") or 0)
            f = int(nd.get("f") or 0)
            if o and not f:
                return (0, nid)
            if c and not f:
                return (1, nid)
            if f:
                return (2, nid)
            return (3, nid)

        def _emit(nid: int, color_is_black: bool, depth: int) -> str:
            if nid in visited or depth > 120:
                return ""
            visited.add(nid)
            nd = andata.get(str(nid))
            if not isinstance(nd, dict):
                return ""
            pt = str(nd.get("pt") or "").strip()
            subs = [s for s in (nd.get("subs") or []) if str(s) in andata and s not in visited]
            subs.sort(key=_sort_key)

            node_s = ""
            if nid != 0:
                if len(pt) == 2 and pt.isalpha():
                    col = "B" if color_is_black else "W"
                    node_s += f";{col}[{pt.lower()}]"
                else:
                    return ""
                o = int(nd.get("o") or 0)
                c = int(nd.get("c") or 0)
                f = int(nd.get("f") or 0)
                tip = str(nd.get("tip") or "").strip()
                is_leaf = len(subs) == 0
                comment_parts = []
                if is_leaf:
                    if o and not f:
                        comment_parts.append("RIGHT")
                    elif f:
                        comment_parts.append("WRONG")
                    elif c:
                        comment_parts.append("CHANGE")
                if tip:
                    comment_parts.append(tip)
                if comment_parts:
                    node_s += f"C[{escape_sgf(' '.join(comment_parts))}]"

            next_black = color_is_black if nid == 0 else (not color_is_black)
            if len(subs) == 1:
                node_s += _emit(subs[0], next_black, depth + 1)
            elif len(subs) > 1:
                for sid in subs:
                    sub_s = _emit(sid, next_black, depth + 1)
                    if sub_s:
                        node_s += f"({sub_s})"
            return node_s

        parts.append(_emit(0, blackfirst, 0))

    parts.append(")")
    return "".join(parts)


def inject_sgf_gn_prefix(sgf: str, gn_text: str) -> str:
    """Safely inject GN[...] into root node when absent."""
    if re.search(r"(?<![A-Za-z])GN\[", sgf[:400]):
        return sgf
    idx = sgf.find("CA[UTF-8]")
    if idx >= 0:
        ins = idx + len("CA[UTF-8]")
        return sgf[:ins] + f"GN[{escape_sgf(gn_text)}]" + sgf[ins:]
    idx = sgf.find(";")
    if idx >= 0:
        return sgf[: idx + 1] + f"GN[{escape_sgf(gn_text)}]" + sgf[idx + 1 :]
    return sgf


# ---------------------------------------------------------------------------
# Helpers to feed ZIP writers
# ---------------------------------------------------------------------------

def _process_and_write_sgf_bytes(
    zf: zipfile.ZipFile,
    entry_base: str,
    raw: bytes,
    stats: PackStats,
    renamed_mgt: bool = False,
    gn_hint: Optional[str] = None,
) -> None:
    stats.scanned += 1
    if renamed_mgt:
        stats.renamed_mgt += 1
    if not raw or len(raw) < 6:
        stats.skipped_broken += 1
        return
    text, tag = decode_bytes_robust(raw)
    if tag == "double_utf8":
        stats.repaired_double_utf8 += 1
    elif tag == "damaged_utf8":
        stats.repaired_damaged_utf8 += 1
    elif tag.startswith(("ca:", "legacy:", "fallback:")) and tag not in ("ca:utf-8",):
        stats.decoded_legacy_cjk += 1

    trees, rep_syntax, rep_pl, was_split = repair_and_split_sgf(text)
    if not trees:
        stats.skipped_broken += 1
        return
    if rep_syntax:
        stats.repaired_syntax += 1
    if rep_pl:
        stats.repaired_pl += 1
    if was_split:
        stats.split_trees += len(trees) - 1

    base = sanitize_zip_entry(entry_base)
    if base.lower().endswith(".mgt"):
        base = base[:-4] + ".sgf"
    elif not base.lower().endswith(".sgf"):
        base += ".sgf"

    if len(trees) == 1:
        body = trees[0]
        if gn_hint:
            body = inject_sgf_gn_prefix(body, gn_hint)
        out_name = base
        seen: Optional[set] = getattr(zf, "_lanke_seen", None)
        if seen is None:
            seen = set()
            setattr(zf, "_lanke_seen", seen)
        if out_name in seen:
            stem = out_name[:-4]
            idx = 2
            while f"{stem}_{idx}.sgf" in seen:
                idx += 1
            out_name = f"{stem}_{idx}.sgf"
        seen.add(out_name)
        _write_utf8_zip(zf, out_name, body)
        stats.kept += 1
    else:
        stem = base[:-4]
        seen: Optional[set] = getattr(zf, "_lanke_seen", None)
        if seen is None:
            seen = set()
            setattr(zf, "_lanke_seen", seen)
        for idx, t in enumerate(trees, 1):
            if gn_hint:
                t = inject_sgf_gn_prefix(t, f"{gn_hint} #{idx}")
            out_name = f"{stem}_{idx:04d}.sgf"
            if out_name in seen:
                n = 2
                while f"{stem}_{idx:04d}_{n}.sgf" in seen:
                    n += 1
                out_name = f"{stem}_{idx:04d}_{n}.sgf"
            seen.add(out_name)
            _write_utf8_zip(zf, out_name, t)
            stats.kept += 1


def _write_utf8_zip(zf: zipfile.ZipFile, name: str, content: str | bytes) -> None:
    zi = zipfile.ZipInfo(sanitize_zip_entry(name))
    zi.flag_bits |= 0x800  # explicit UTF-8 filename flag
    zi.compress_type = zipfile.ZIP_DEFLATED
    zi.date_time = (2026, 12, 29, 0, 0, 0)
    payload = content.encode("utf-8") if isinstance(content, str) else content
    zf.writestr(zi, payload)


def _finalize_zip(zf_path: Path, stats: PackStats) -> None:
    stats.output_zip = str(zf_path)
    stats.output_bytes = zf_path.stat().st_size if zf_path.exists() else 0


def _process_directory_sgfs(
    src_dir: Path,
    zf: zipfile.ZipFile,
    prefix: str,
    stats: PackStats,
) -> None:
    for root, dirs, files in os.walk(src_dir):
        dirs[:] = sorted(d for d in dirs if d not in (".git", "__MACOSX"))
        for fname in sorted(files):
            rel = os.path.relpath(os.path.join(root, fname), src_dir).replace("\\", "/")
            if is_junk_relpath(rel):
                stats.skipped_junk += 1
                continue
            ext = os.path.splitext(fname)[1].lower()
            if ext not in (".sgf", ".mgt"):
                if ext in JUNK_EXTS or ext in (".md", ".txt", ".json", ".csv", ""):
                    stats.skipped_junk += 1
                continue
            full = os.path.join(root, fname)
            with open(full, "rb") as fp:
                raw = fp.read()
            _process_and_write_sgf_bytes(
                zf, f"{prefix}/{rel}", raw, stats, renamed_mgt=(ext == ".mgt")
            )


# ---------------------------------------------------------------------------
# Subcommand: prepare
# ---------------------------------------------------------------------------

def cmd_prepare(src_root: Path, out_root: Path) -> None:
    t0 = time.time()
    all_stats: List[PackStats] = []

    def make_zip(tier: str, category: str, filename: str) -> Tuple[Path, zipfile.ZipFile]:
        dst = out_root / tier / category / filename
        dst.parent.mkdir(parents=True, exist_ok=True)
        return dst, zipfile.ZipFile(dst, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6)

    # 1. open_license/records
    for pack_name, rel in [
        ("cwi_games", "01_棋谱库_records/open_license/cwi_games"),
        ("lucidtree_pro_23k", "01_棋谱库_records/open_license/lucidtree_pro_23k"),
        ("alphago_all", "01_棋谱库_records/open_license/alphago_all"),
        ("katago_rating_latest", "01_棋谱库_records/open_license/katago_rating_latest"),
    ]:
        p = src_root / rel
        if not p.is_dir():
            continue
        st = PackStats(pack_name, "open_license", "records")
        zp, zf = make_zip(st.tier, st.category, f"{pack_name}.zip")
        with zf:
            _process_directory_sgfs(p, zf, pack_name, st)
        _finalize_zip(zp, st)
        all_stats.append(st)
        print(f"[done] {st.tier}/{st.category}/{pack_name}: kept={st.kept} broken={st.skipped_broken} size={st.output_bytes/1e6:.2f}MB")

    # 2. open_license/joseki
    st_j = PackStats("open_joseki_bundle", "open_license", "joseki")
    zp, zf = make_zip(st_j.tier, st_j.category, "open_joseki_bundle.zip")
    with zf:
        for name in ("great_joseki_compendium", "kogo_en_2014", "kogo_cn", "pachi_modern_josekifix"):
            p = src_root / "02_定式大全_joseki/open_license" / name
            if p.is_dir():
                _process_directory_sgfs(p, zf, name, st_j)
    _finalize_zip(zp, st_j)
    all_stats.append(st_j)
    print(f"[done] {st_j.tier}/{st_j.category}: kept={st_j.kept} size={st_j.output_bytes/1e6:.2f}MB")

    # 3. open_license/dojo
    for pack_name in ("gogameguru_weekly_420", "pd_kanzufu_and_xxqj"):
        p = src_root / "04_死活道场_dojo/open_license" / pack_name
        if not p.is_dir():
            continue
        st = PackStats(pack_name, "open_license", "dojo")
        zp, zf = make_zip(st.tier, st.category, f"{pack_name}.zip")
        with zf:
            _process_directory_sgfs(p, zf, pack_name, st)
        _finalize_zip(zp, st)
        all_stats.append(st)
        print(f"[done] {st.tier}/{st.category}/{pack_name}: kept={st.kept} size={st.output_bytes/1e6:.2f}MB")

    # 4. open_license/classroom
    st_c = PackStats("open_classroom_sgf", "open_license", "classroom")
    zp, zf = make_zip(st_c.tier, st_c.category, "open_classroom_sgf.zip")
    with zf:
        for name in ("ethankennerly_go_tutorial_sgf", "q5go_lessons_sgf"):
            p = src_root / "03_围棋教室_classroom/open_license" / name
            if p.is_dir():
                _process_directory_sgfs(p, zf, name, st_c)
        # Preserve geekhuashan original Chinese JSON lesson packs (skip duplicate GGG sgfs)
        gh_extra = src_root / "03_围棋教室_classroom/open_license/geekhuashan_go_coach/data/original-extra"
        if gh_extra.is_dir():
            for jf in sorted(gh_extra.glob("*.json")):
                _write_utf8_zip(zf, f"geekhuashan_original_extra/{jf.name}", jf.read_bytes())
                st_c.scanned += 1
                st_c.kept += 1
        st_c.notes.append("Skipped geekhuashan GGG duplicate SGFs (already in open_license/dojo/gogameguru_weekly_420.zip).")
    _finalize_zip(zp, st_c)
    all_stats.append(st_c)
    print(f"[done] {st_c.tier}/{st_c.category}: kept={st_c.kept} size={st_c.output_bytes/1e6:.2f}MB")

    # 5. personal_use_only/records: foxwq_pro_10k
    p_fox = src_root / "01_棋谱库_records/personal_use_only/foxwq_pro_10k"
    if p_fox.is_dir():
        lm = CjkLanguageModel()
        lm.seed_defaults()
        lm.train_from_directory(p_fox, max_files=12000)
        lm.train_from_zip(out_root / "open_license/records/cwi_games.zip", max_entries=4000)
        lm.train_from_zip(out_root / "open_license/records/lucidtree_pro_23k.zip", max_entries=4000)
        lm.finalize()
        global _DEFAULT_LM
        _DEFAULT_LM = lm
        st = PackStats("foxwq_pro_10k", "personal_use_only", "records")
        zp, zf = make_zip(st.tier, st.category, "foxwq_pro_10k.zip")
        with zf:
            _process_directory_sgfs(p_fox, zf, "foxwq_pro_10k", st)
        _finalize_zip(zp, st)
        all_stats.append(st)
        print(f"[done] {st.tier}/{st.category}/foxwq_pro_10k: kept={st.kept} damaged_utf8={st.repaired_damaged_utf8} size={st.output_bytes/1e6:.2f}MB")

    # 6. personal_use_only/records: yenw_pro_ai (split line-SGFs)
    p_yenw = src_root / "01_棋谱库_records/personal_use_only/yenw_pro_ai"
    if p_yenw.is_dir():
        st = PackStats("yenw_pro_ai", "personal_use_only", "records")
        zp, zf = make_zip(st.tier, st.category, "yenw_pro_ai.zip")
        with zf:
            for tf in sorted(p_yenw.glob("*.txt")):
                stem = tf.stem
                with open(tf, "rb") as fp:
                    for idx, raw_line in enumerate(fp, 1):
                        raw_line = raw_line.strip()
                        if not raw_line:
                            continue
                        _process_and_write_sgf_bytes(
                            zf, f"yenw_pro_ai/{stem}/{idx:06d}.sgf", raw_line, st
                        )
        _finalize_zip(zp, st)
        all_stats.append(st)
        print(f"[done] {st.tier}/{st.category}/yenw_pro_ai: kept={st.kept} broken={st.skipped_broken} size={st.output_bytes/1e6:.2f}MB")

    # 7. personal_use_only/dojo: 101books_22k_cn (JSON -> multi-branch UTF-8 SGF)
    p_101 = src_root / "04_死活道场_dojo/personal_use_only/101books_22k_cn/problems"
    if p_101.is_dir():
        st = PackStats("101books_22k_cn", "personal_use_only", "dojo")
        zp, zf = make_zip(st.tier, st.category, "101books_22k_cn.zip")
        with zf:
            for root, dirs, files in os.walk(p_101):
                dirs[:] = sorted(dirs)
                for fname in sorted(files):
                    ext = os.path.splitext(fname)[1].lower()
                    if ext != ".json":
                        if ext in (".sgf", ".gnos", ".solution", ".tex", ".pdf"):
                            st.skipped_junk += 1
                        continue
                    full = os.path.join(root, fname)
                    rel = os.path.relpath(full, p_101).replace("\\", "/")
                    st.scanned += 1
                    with open(full, "rb") as fp:
                        sgf = convert_101books_json(fp.read())
                    if sgf is None:
                        st.skipped_broken += 1
                        continue
                    st.converted_json += 1
                    out_name = f"101books/{rel[:-5]}.sgf"
                    _write_utf8_zip(zf, out_name, sgf)
                    st.kept += 1
        st.notes.append("Converted from full-branching .json (preserving board size `lu`, `blackfirst`, and `o`/`c`/`f` solution trees + tips).")
        _finalize_zip(zp, st)
        all_stats.append(st)
        print(f"[done] {st.tier}/{st.category}/101books_22k_cn: kept={st.kept} broken={st.skipped_broken} size={st.output_bytes/1e6:.2f}MB")

    # 8. personal_use_only/dojo: schancel_goproblems_6k & wildfox_cn_sgf_utf8
    for pack_name in ("schancel_goproblems_6k", "wildfox_cn_sgf_utf8"):
        p = src_root / "04_死活道场_dojo/personal_use_only" / pack_name
        if not p.is_dir():
            continue
        st = PackStats(pack_name, "personal_use_only", "dojo")
        zp, zf = make_zip(st.tier, st.category, f"{pack_name}.zip")
        with zf:
            _process_directory_sgfs(p, zf, pack_name, st)
        _finalize_zip(zp, st)
        all_stats.append(st)
        print(f"[done] {st.tier}/{st.category}/{pack_name}: kept={st.kept} legacy={st.decoded_legacy_cjk} broken={st.skipped_broken} size={st.output_bytes/1e6:.2f}MB")

    # 9. personal_use_only/joseki: alphago_teach_book
    p_agb = src_root / "02_定式大全_joseki/open_license/alphago_teach_book"
    if p_agb.is_dir():
        st = PackStats("alphago_teach_book", "personal_use_only", "joseki")
        zp, zf = make_zip(st.tier, st.category, "alphago_teach_book.zip")
        with zf:
            _process_directory_sgfs(p_agb, zf, "alphago_teach_book", st)
        st.notes.append("DeepMind proprietary teaching tree; placed in personal_use_only/.")
        _finalize_zip(zp, st)
        all_stats.append(st)

    # 10. qipu.zip (curated single-pass streaming split into records/dojo/joseki/classroom)
    qipu_zip = src_root / "05_手动登录下载放这里_manual/qipu.zip"
    if qipu_zip.is_file():
        st_q_rec = PackStats("qipu_pro_and_classic", "personal_use_only", "records")
        st_q_dojo = PackStats("qipu_dojo_curated", "personal_use_only", "dojo")
        st_q_jos = PackStats("qipu_joseki_classic", "personal_use_only", "joseki")
        st_q_cls = PackStats("qipu_classroom_annotated", "personal_use_only", "classroom")

        zp_rec, zf_rec = make_zip(st_q_rec.tier, st_q_rec.category, "qipu_pro_and_classic.zip")
        zp_dojo, zf_dojo = make_zip(st_q_dojo.tier, st_q_dojo.category, "qipu_dojo_curated.zip")
        zp_jos, zf_jos = make_zip(st_q_jos.tier, st_q_jos.category, "qipu_joseki_classic.zip")
        zp_cls, zf_cls = make_zip(st_q_cls.tier, st_q_cls.category, "qipu_classroom_annotated.zip")

        with zipfile.ZipFile(qipu_zip, "r") as src_z, zf_rec, zf_dojo, zf_jos, zf_cls:
            # Build index.csv map for qipu/sgf/ (Tsumego Hero)
            tsumego_meta: Dict[str, str] = {}
            for info in src_z.infolist():
                dname = decode_zip_name(info)
                if dname == "qipu/index.csv":
                    txt = src_z.read(info).decode("utf-8-sig", errors="replace")
                    reader = csv.DictReader(io.StringIO(txt))
                    for row in reader:
                        key = f"{row.get('collection','')}/{row.get('file','')}"
                        label = f"赵治勋死活 {row.get('cn','')} #{row.get('seq_in_part','')} ({row.get('corner','')})"
                        tsumego_meta[key] = label.strip()
                    break

            for info in src_z.infolist():
                if info.is_dir():
                    continue
                dname = decode_zip_name(info)
                if is_junk_relpath(dname):
                    st_q_rec.skipped_junk += 1
                    continue

                # Nested top-level 5 pro game packs
                parts = dname.split("/")
                if len(parts) == 2 and parts[0] == "qipu" and parts[1] in QIPU_PRO_TOP_ZIPS:
                    slug = QIPU_PRO_TOP_ZIPS[parts[1]]
                    nested_bytes = src_z.read(info)
                    with zipfile.ZipFile(io.BytesIO(nested_bytes)) as nz:
                        for ninfo in nz.infolist():
                            if ninfo.is_dir():
                                continue
                            nd = decode_zip_name(ninfo)
                            if is_junk_relpath(nd):
                                st_q_rec.skipped_junk += 1
                                continue
                            ext = os.path.splitext(nd)[1].lower()
                            if ext in (".sgf", ".mgt"):
                                _process_and_write_sgf_bytes(
                                    zf_rec,
                                    f"qipu_modern/{slug}/{nd}",
                                    nz.read(ninfo),
                                    st_q_rec,
                                    renamed_mgt=(ext == ".mgt"),
                                )
                    continue

                # ugo-classic/xxqj.zip (ONLY irreplaceable archive in ugo-classic)
                if dname == "qipu/ugo-classic/xxqj.zip":
                    nested_bytes = src_z.read(info)
                    with zipfile.ZipFile(io.BytesIO(nested_bytes)) as nz:
                        for ninfo in nz.infolist():
                            nd = decode_zip_name(ninfo)
                            if nd.lower().endswith(".sgf") and not is_junk_relpath(nd):
                                _process_and_write_sgf_bytes(
                                    zf_dojo,
                                    f"xxqj_complete/{os.path.basename(nd)}",
                                    nz.read(ninfo),
                                    st_q_dojo,
                                    gn_hint="玄玄棋经",
                                )
                    continue

                # Tsumego Hero / Cho Chikun graded encyclopedia
                if dname.startswith("qipu/sgf/") and dname.lower().endswith(".sgf"):
                    sub = dname[len("qipu/sgf/"):]
                    gn_hint = tsumego_meta.get(sub)
                    _process_and_write_sgf_bytes(
                        zf_dojo, f"cho_tsumego_hero/{sub}", src_z.read(info), st_q_dojo, gn_hint=gn_hint
                    )
                    continue

                # guishou-moshou
                if dname.startswith("qipu/guishou-moshou/") and dname.lower().endswith(".sgf"):
                    sub = dname[len("qipu/guishou-moshou/"):]
                    _process_and_write_sgf_bytes(
                        zf_dojo, f"guishou_moshou/{sub}", src_z.read(info), st_q_dojo
                    )
                    continue

                # cho-encyclopedia lee-chang-ho.sgf (AI dynamic judge only — 0 static answers)
                if dname.endswith("/cho-encyclopedia/tasuki2sgf/generated/lee-chang-ho.sgf"):
                    txt, tag = decode_bytes_robust(src_z.read(info))
                    items = split_outer_variations_to_sgfs(txt)
                    for idx, item in enumerate(items, 1):
                        _write_utf8_zip(zf_dojo, f"ai-judge-only/lee_changho_selected/{idx:04d}.sgf", item)
                        st_q_dojo.scanned += 1
                        st_q_dojo.kept += 1
                    st_q_dojo.split_trees += max(0, len(items) - 1)
                    continue

                # flygo_classic/extracted/
                if dname.startswith("qipu/flygo_classic/extracted/"):
                    sub = dname[len("qipu/flygo_classic/extracted/"):]
                    top_dir = sub.split("/", 1)[0]
                    ext = os.path.splitext(sub)[1].lower()

                    # Unpack TengZeXiuXing_Title_All/棋圣战.zip (the one zip missed by extraction)
                    if top_dir == "TengZeXiuXing_Title_All" and sub.endswith("棋圣战.zip"):
                        nested_bytes = src_z.read(info)
                        with zipfile.ZipFile(io.BytesIO(nested_bytes)) as nz:
                            for ninfo in nz.infolist():
                                if ninfo.is_dir():
                                    continue
                                nd = decode_zip_name(ninfo)
                                next_ext = os.path.splitext(nd)[1].lower()
                                if next_ext in (".sgf", ".mgt") and not is_junk_relpath(nd):
                                    _process_and_write_sgf_bytes(
                                        zf_rec,
                                        f"flygo/TengZeXiuXing_Title_All/棋圣战/{nd}",
                                        nz.read(ninfo),
                                        st_q_rec,
                                        renamed_mgt=(next_ext == ".mgt"),
                                    )
                        continue

                    if ext not in (".sgf", ".mgt"):
                        st_q_rec.skipped_junk += 1
                        continue
                    if top_dir in QIPU_SKIP_FLYGO_DIRS:
                        st_q_dojo.skipped_junk += 1
                        continue

                    raw = src_z.read(info)
                    if top_dir in QIPU_DOJO_DIRS:
                        _process_and_write_sgf_bytes(
                            zf_dojo, f"flygo_dojo/{sub}", raw, st_q_dojo, renamed_mgt=(ext == ".mgt")
                        )
                        # Also cross-index WuQingYuan_DeathAndLive into classroom annotated pack
                        if top_dir in QIPU_CLASSROOM_DIRS:
                            _process_and_write_sgf_bytes(
                                zf_cls, f"classroom/{sub}", raw, st_q_cls, renamed_mgt=(ext == ".mgt")
                            )
                    elif top_dir in QIPU_JOSEKI_DIRS:
                        _process_and_write_sgf_bytes(
                            zf_jos, f"classic_joseki/{sub}", raw, st_q_jos, renamed_mgt=(ext == ".mgt")
                        )
                    else:
                        _process_and_write_sgf_bytes(
                            zf_rec, f"flygo/{sub}", raw, st_q_rec, renamed_mgt=(ext == ".mgt")
                        )
                        if top_dir in QIPU_CLASSROOM_DIRS:
                            _process_and_write_sgf_bytes(
                                zf_cls, f"classroom/{sub}", raw, st_q_cls, renamed_mgt=(ext == ".mgt")
                            )
                    continue

                # Skip duplicate zips, probe/, _scripts/, manifests/, etc.
                st_q_rec.skipped_junk += 1

        st_q_dojo.notes.append("Includes `ai-judge-only/lee_changho_selected/` (no static answers, KataGo dynamic judge).")
        for zp_i, st_i in [
            (zp_rec, st_q_rec), (zp_dojo, st_q_dojo), (zp_jos, st_q_jos), (zp_cls, st_q_cls)
        ]:
            _finalize_zip(zp_i, st_i)
            all_stats.append(st_i)
            print(f"[done] {st_i.tier}/{st_i.category}/{st_i.name}: kept={st_i.kept} legacy={st_i.decoded_legacy_cjk} split={st_i.split_trees} broken={st_i.skipped_broken} size={st_i.output_bytes/1e6:.2f}MB")

    write_report(out_root / "REPORT.md", all_stats, time.time() - t0)
    print(f"\nAll done in {time.time() - t0:.1f}s -> {out_root / 'REPORT.md'}")


def write_report(path: Path, all_stats: List[PackStats], elapsed: float) -> None:
    lines = [
        "# LanKe Go Packs Preprocessing Report",
        "",
        f"Generated in **{elapsed:.1f}s** by `scripts/prepare_go_packs.py` (original `dist/go_packs/` untouched).",
        "",
        "> **Copyright separation**: Only `open_license/` packs are safe for a public GitHub Release.",
        "> `personal_use_only/` packs are strictly for local personal import.",
        "",
        "| Tier | Category | Pack | Scanned | Kept | Legacy Enc | Double UTF-8 | Damaged UTF-8 | Syntax Fix | PL[1/2] | Split Trees | JSON->SGF | .mgt->.sgf | Skipped Junk | Skipped Broken | ZIP Size |",
        "|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|",
    ]
    tot_kept = 0
    tot_bytes = 0
    open_bytes = 0
    for st in all_stats:
        tot_kept += st.kept
        tot_bytes += st.output_bytes
        if st.tier == "open_license":
            open_bytes += st.output_bytes
        lines.append(
            f"| `{st.tier}` | `{st.category}` | `{st.name}` | {st.scanned} | **{st.kept}** "
            f"| {st.decoded_legacy_cjk} | {st.repaired_double_utf8} | {st.repaired_damaged_utf8} "
            f"| {st.repaired_syntax} | {st.repaired_pl} | {st.split_trees} | {st.converted_json} "
            f"| {st.renamed_mgt} | {st.skipped_junk} | {st.skipped_broken} "
            f"| {st.output_bytes / (1024 * 1024):.2f} MiB |"
        )
    lines.extend([
        "",
        f"**Totals**: **{tot_kept:,}** clean SGF/lesson items · **{tot_bytes / (1024 * 1024):.2f} MiB** compressed total "
        f"(of which **`open_license/` = {open_bytes / (1024 * 1024):.2f} MiB**).",
        "",
        "## Notes",
    ])
    for st in all_stats:
        for n in st.notes:
            lines.append(f"- `{st.name}`: {n}")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")


# ---------------------------------------------------------------------------
# Subcommand: gen-encoding-fixture
# ---------------------------------------------------------------------------

def _make_base_sgf(pb: str, pw: str, gn: str, comment: str, ca: Optional[str] = None,
                   pl: Optional[str] = None, moves: Optional[List[Tuple[str, str]]] = None) -> str:
    mv_list = moves or [("B", "pd"), ("W", "dd"), ("B", "pq"), ("W", "dp")]
    root = "(;GM[1]FF[4]SZ[19]"
    if ca:
        root += f"CA[{ca}]"
    if pl:
        root += f"PL[{pl}]"
    root += f"GN[{escape_sgf(gn)}]PB[{escape_sgf(pb)}]PW[{escape_sgf(pw)}]C[{escape_sgf(comment)}]"
    body = "".join(f";{c}[{p}]" for c, p in mv_list)
    return root + body + ")"


def _double_encode_utf8(s: str) -> bytes:
    raw = s.encode("utf-8")
    mojibake = raw.decode("latin-1")
    return mojibake.encode("utf-8")


def _damage_utf8_cp1252(s: str) -> bytes:
    # Replace CP1252 undefined bytes (0x81,0x8D,0x8F,0x90,0x9D) with b'?'
    raw = s.encode("utf-8")
    out = bytearray()
    for b in raw:
        if b in (0x81, 0x8D, 0x8F, 0x90, 0x9D):
            out.append(0x3F)
        else:
            out.append(b)
    return bytes(out)


def cmd_gen_fixture(out_zip: Path, out_manifest: Path, seed: int) -> None:
    rng = random.Random(seed)
    cases: List[Dict] = []

    out_zip.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(out_zip, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        def add_entry(name: str, payload: bytes, *, utf8_flag: bool = True,
                      raw_name: Optional[bytes] = None, expect_ignore: bool = False,
                      expected: Optional[Dict] = None) -> None:
            zi = zipfile.ZipInfo(name)
            zi.date_time = (2026, 12, 29, 0, 0, 0)
            zi.compress_type = zipfile.ZIP_DEFLATED
            if utf8_flag:
                zi.flag_bits |= 0x800
            else:
                zi.flag_bits &= ~0x800
            if raw_name is not None:
                # Encode via cp437 placeholder so zipfile writes exact raw bytes when flag=0
                zi.filename = raw_name.decode("cp437")
            zf.writestr(zi, payload)
            rec = {
                "entry": name,
                "expect_ignore": expect_ignore,
            }
            if expected:
                rec.update(expected)
            cases.append(rec)

        # Decoy junk entries (must be ignored by Rust importer!)
        add_entry("__MACOSX/._fake_game.sgf", b"\x00\x05\x16\x07Mac OS X", expect_ignore=True)
        add_entry("sub/._apple_double.sgf", b"\x00\x05\x16\x07Mac OS X", expect_ignore=True)
        add_entry("sub/.DS_Store", b"\x00\x00\x00\x01Bud1", expect_ignore=True)
        add_entry("sub/empty_zero.sgf", b"", expect_ignore=True)

        # 1. Core encodings: UTF-8, UTF-8 BOM, UTF-16LE BOM, UTF-16BE BOM
        cn_samples = [
            ("柯洁", "申真谞", "烂柯杯决赛第一局", "黑棋小飞守角，布局均衡。"),
            ("吴清源", "本因坊秀哉", "十番棋名局赏析", "三三开局，堪称现代围棋革命。"),
            ("常昊", "李昌镐", "应氏杯五番棋", "官子阶段精细无比，值得反复打谱。"),
            ("古力", "李世石", "三星杯力战谱", "中腹贴身肉搏，双方互不相让。"),
        ]
        # UTF-8 no BOM
        s = _make_base_sgf(*cn_samples[0], ca="UTF-8", moves=[("B", "pd"), ("W", "dd"), ("B", "pq"), ("W", "dp"), ("B", "fc")])
        add_entry("enc_utf8_nobom.sgf", s.encode("utf-8"), expected={
            "pb": "柯洁", "pw": "申真谞", "comment_contains": "布局均衡", "moves": 5, "initial_player": "B"
        })
        # UTF-8 BOM
        s = _make_base_sgf(*cn_samples[1], ca="UTF-8", moves=[("B", "cc"), ("W", "pp"), ("B", "pc"), ("W", "dp")])
        add_entry("enc_utf8_bom.sgf", b"\xef\xbb\xbf" + s.encode("utf-8"), expected={
            "pb": "吴清源", "pw": "本因坊秀哉", "comment_contains": "三三开局", "moves": 4, "initial_player": "B"
        })
        # UTF-16LE BOM
        s = _make_base_sgf(*cn_samples[2], ca="UTF-16LE", moves=[("B", "qd"), ("W", "dd"), ("B", "cp")])
        add_entry("enc_utf16le_bom.sgf", b"\xff\xfe" + s.encode("utf-16-le"), expected={
            "pb": "常昊", "pw": "李昌镐", "comment_contains": "官子阶段", "moves": 3, "initial_player": "B"
        })
        # UTF-16BE BOM
        s = _make_base_sgf(*cn_samples[3], ca="UTF-16BE", moves=[("B", "pd"), ("W", "dc"), ("B", "pq")])
        add_entry("enc_utf16be_bom.sgf", b"\xfe\xff" + s.encode("utf-16-be"), expected={
            "pb": "古力", "pw": "李世石", "comment_contains": "贴身肉搏", "moves": 3, "initial_player": "B"
        })

        # 2. GB18030 / GBK variants (CA aliases, CA after non-ASCII GN[], no CA[])
        for idx, (ca_decl, after_gn, label) in enumerate([
            ("gb2312", False, "gbk_ca_gb2312"),
            ("GBK", False, "gbk_ca_gbk"),
            ("cp936", False, "gbk_ca_cp936"),
            ("gb2312", True, "gbk_ca_after_non_ascii"),
            (None, False, "gbk_no_ca"),
        ]):
            mv_cnt = 4 + idx
            mvs = [("B" if i % 2 == 0 else "W", chr(ord('a') + 3 + i) + chr(ord('a') + 3)) for i in range(mv_cnt)]
            if after_gn:
                sgf = (
                    f"(;GM[1]FF[4]SZ[19]GN[第{idx}届中文名局]CA[{ca_decl}]"
                    f"PB[聂卫平]PW[藤泽秀行]C[中日围棋擂台赛关键一局，黑棋腾挪成功。]"
                    + "".join(f";{c}[{p}]" for c, p in mvs) + ")"
                )
            else:
                sgf = _make_base_sgf("聂卫平", "藤泽秀行", f"擂台赛第{idx}局", "中日围棋擂台赛关键一局，黑棋腾挪成功。", ca=ca_decl, moves=mvs)
            add_entry(f"{label}.sgf", sgf.encode("gb18030"), expected={
                "pb": "聂卫平", "pw": "藤泽秀行", "comment_contains": "腾挪成功", "moves": mv_cnt, "initial_player": "B"
            })

        # 3. Big5, Shift_JIS, EUC-KR, Windows-1252
        s_big5 = _make_base_sgf("張栩", "周俊勳", "繁體棋譜測試", "這是一局經典的傳統圍棋名局對決。", ca="big-5",
                                moves=[("B", "pd"), ("W", "dc"), ("B", "qp"), ("W", "eq")])
        add_entry("enc_big5_alias.sgf", s_big5.encode("big5"), expected={
            "pb": "張栩", "pw": "周俊勳", "comment_contains": "經典", "moves": 4, "initial_player": "B"
        })
        s_big5_no_ca = _make_base_sgf("林海峰", "王銘琬", "臺灣名人戰", "棋逢對手，雙方在邊角展開激戰。", ca=None,
                                      moves=[("B", "qd"), ("W", "dp"), ("B", "dd")])
        add_entry("enc_big5_no_ca.sgf", s_big5_no_ca.encode("big5"), expected={
            "pb": "林海峰", "pw": "王銘琬", "comment_contains": "邊角", "moves": 3, "initial_player": "B"
        })
        s_sjis = _make_base_sgf("井山裕太", "一力遼", "棋聖戦挑戦手合", "黒のツケから白が反発して激しい戦いになった。", ca="cp932",
                                moves=[("B", "pd"), ("W", "dd"), ("B", "pp"), ("W", "dp"), ("B", "cf")])
        add_entry("enc_sjis_cp932.sgf", s_sjis.encode("shift_jis"), expected={
            "pb": "井山裕太", "pw": "一力遼", "comment_contains": "激しい戦い", "moves": 5, "initial_player": "B"
        })
        s_sjis_no_ca = _make_base_sgf("趙治勲", "小林光一", "名人戦第7局", "この一手は気迫のこもった勝負手である。", ca=None,
                                      moves=[("B", "qd"), ("W", "cd"), ("B", "pq"), ("W", "cp")])
        add_entry("enc_sjis_no_ca.sgf", s_sjis_no_ca.encode("shift_jis"), expected={
            "pb": "趙治勲", "pw": "小林光一", "comment_contains": "勝負手", "moves": 4, "initial_player": "B"
        })
        s_euckr = _make_base_sgf("신진서", "박정환", "삼성화재배 결승", "흑이 좌상귀를 침입하여 치열한 전투가 시작되었다.", ca="euc_kr",
                                 moves=[("B", "pd"), ("W", "dd"), ("B", "dp"), ("W", "pp"), ("B", "fc"), ("W", "df")])
        add_entry("enc_euckr_alias.sgf", s_euckr.encode("euc-kr"), expected={
            "pb": "신진서", "pw": "박정환", "comment_contains": "전투", "moves": 6, "initial_player": "B"
        })
        s_euckr_no_ca = _make_base_sgf("이창호", "조훈현", "국수전 도전기", "이창호의 정교한 끝내기가 돋보이는 명국이다.", ca=None,
                                       moves=[("B", "qd"), ("W", "dd"), ("B", "pp"), ("W", "dc"), ("B", "ed")])
        add_entry("enc_euckr_no_ca.sgf", s_euckr_no_ca.encode("euc-kr"), expected={
            "pb": "이창호", "pw": "조훈현", "comment_contains": "끝내기", "moves": 5, "initial_player": "B"
        })
        s_latin = _make_base_sgf("Dimas Cabré", "José Müller", "Torneo España", "Una partida clásica muy interesante.", ca="ISO-8859-1",
                                 moves=[("B", "pd"), ("W", "dp"), ("B", "dd")])
        add_entry("enc_latin1.sgf", s_latin.encode("windows-1252"), expected={
            "pb": "Dimas Cabré", "pw": "José Müller", "comment_contains": "clásica", "moves": 3, "initial_player": "B"
        })

        # 4. Adversarial encoding traps!
        # 4a. UTF-8 falsely declaring CA[gb2312] (guishou-moshou real bug!)
        s_adv1 = _make_base_sgf("陈耀烨", "时越", "百灵杯决赛", "黑棋二路潜入，白棋冷静应对。", ca="gb2312",
                                moves=[("B", "pd"), ("W", "dc"), ("B", "pq"), ("W", "dp"), ("B", "oc"), ("W", "mc")])
        add_entry("adv_utf8_fake_ca_gb2312.sgf", s_adv1.encode("utf-8"), expected={
            "pb": "陈耀烨", "pw": "时越", "comment_contains": "二路潜入", "moves": 6, "initial_player": "B"
        })
        # 4b. UTF-8 falsely declaring CA[ISO-8859-1]
        s_adv2 = _make_base_sgf("芈昱廷", "辜梓豪", "梦百合杯", "白棋中腹打入，黑棋厚实封锁。", ca="ISO-8859-1",
                                moves=[("B", "qd"), ("W", "dd"), ("B", "cp"), ("W", "pp")])
        add_entry("adv_utf8_fake_ca_latin1.sgf", s_adv2.encode("utf-8"), expected={
            "pb": "芈昱廷", "pw": "辜梓豪", "comment_contains": "厚实封锁", "moves": 4, "initial_player": "B"
        })
        # 4c. GBK falsely declaring CA[ISO-8859-1]
        s_adv3 = _make_base_sgf("党毅飞", "杨鼎新", "春兰杯半决赛", "双方在左下角展开复杂劫争，局面扣人心弦。", ca="ISO-8859-1",
                                moves=[("B", "pd"), ("W", "dp"), ("B", "pq"), ("W", "dd"), ("B", "cc")])
        add_entry("adv_gbk_fake_ca_latin1.sgf", s_adv3.encode("gb18030"), expected={
            "pb": "党毅飞", "pw": "杨鼎新", "comment_contains": "复杂劫争", "moves": 5, "initial_player": "B"
        })
        # 4d. Double-encoded UTF-8 (lucidtree_pro_23k real bug!)
        s_adv4 = _make_base_sgf("朴廷桓", "申旻埈", "2025韩国围棋联赛", "序盘平稳推进，中盘激烈对杀。", ca="UTF-8",
                                moves=[("B", "pd"), ("W", "dd"), ("B", "pq"), ("W", "dp"), ("B", "jd")])
        add_entry("adv_double_utf8.sgf", _double_encode_utf8(s_adv4), expected={
            "pb": "朴廷桓", "pw": "申旻埈", "comment_contains": "激烈对杀", "moves": 5, "initial_player": "B"
        })
        # 4e. CP1252-damaged UTF-8 (foxwq_pro_10k real bug!)
        # "野狐职业" has byte 0x8F in '狐' -> turns into '?', while '马逸超', '赵治勋', '中盘战斗非常激烈' stay intact!
        s_adv5 = _make_base_sgf("马逸超", "赵治勋", "野狐职业对局", "双方中盘战斗非常激烈，黑棋最终惊险胜出。", ca=None,
                                moves=[("B", "pd"), ("W", "dd"), ("B", "dp"), ("W", "pp"), ("B", "qf")])
        add_entry("adv_damaged_utf8_foxwq.sgf", _damage_utf8_cp1252(s_adv5), expected={
            "pb": "马逸超", "pw": "赵治勋", "comment_contains": "中盘战斗", "moves": 5, "initial_player": "B"
        })

        # 5. Parser & format edge cases
        # 5a. Prose preamble with `(see ...)` before `(;`
        s_pre = "Archive note (see http://example.com/go) — uploaded 1995.\n\n" + _make_base_sgf(
            "范西屏", "施襄夏", "当湖十局第一局", "经典古谱开局，双方构思恢宏。", ca="UTF-8",
            moves=[("B", "pd"), ("W", "dp"), ("B", "dd"), ("W", "pp")]
        )
        add_entry("edge_prose_preamble.sgf", s_pre.encode("utf-8"), expected={
            "pb": "范西屏", "pw": "施襄夏", "comment_contains": "构思恢宏", "moves": 4, "initial_player": "B"
        })
        # 5b. Truncated missing closing ')'
        s_trunc = _make_base_sgf("黄龙士", "徐星友", "血泪篇", "断尾测试，缺右括号。", ca="UTF-8",
                                 moves=[("B", "pd"), ("W", "dd"), ("B", "pq")])[:-1]
        add_entry("edge_truncated_paren.sgf", s_trunc.encode("utf-8"), expected={
            "pb": "黄龙士", "pw": "徐星友", "comment_contains": "断尾测试", "moves": 3, "initial_player": "B"
        })
        # 5c. Missing leading '('
        s_no_open = ";GM[1]FF[4]CA[UTF-8]SZ[19]PB[李世石]PW[古力]C[缺左括号测试];B[pd];W[dd];B[pq])"
        add_entry("edge_missing_open_paren.sgf", s_no_open.encode("utf-8"), expected={
            "pb": "李世石", "pw": "古力", "comment_contains": "缺左括号", "moves": 3, "initial_player": "B"
        })
        # 5d. PL[1] (Black) and PL[2] (White)
        add_entry("edge_pl1_black.sgf", _make_base_sgf("黑先测试", "白方", "PL1", "PL[1]表示黑先。", ca="UTF-8", pl="1").encode("utf-8"),
                  expected={"pb": "黑先测试", "moves": 4, "initial_player": "B"})
        add_entry("edge_pl2_white.sgf", _make_base_sgf("黑方", "白先测试", "PL2", "PL[2]表示白先。", ca="UTF-8", pl="2").encode("utf-8"),
                  expected={"pw": "白先测试", "moves": 4, "initial_player": "W"})
        # 5e. .mgt extension
        add_entry("edge_mgt_ext.mgt", _make_base_sgf("坂田荣男", "高川格", "MGT格式", "MGT实质是标准SGF。", ca="UTF-8").encode("gb18030"),
                  expected={"pb": "坂田荣男", "pw": "高川格", "comment_contains": "MGT", "moves": 4, "initial_player": "B"})
        # 5f. Multi-tree SGF (2 games in 1 file)
        s_mt = (
            _make_base_sgf("多局A黑", "多局A白", "合集第一局", "多局合集一。", ca="UTF-8", moves=[("B", "pd"), ("W", "dd")])
            + "\n"
            + _make_base_sgf("多局B黑", "多局B白", "合集第二局", "多局合集二。", ca="UTF-8", moves=[("B", "qd"), ("W", "dp"), ("B", "pp")])
        )
        add_entry("edge_multi_tree.sgf", s_mt.encode("utf-8"), expected={
            "pb": "多局A黑", "multi_tree_count": 2, "moves": 2, "initial_player": "B"
        })
        # 5g. Synthetic Tygem .gib (STO 0 <seq> <color> <x> <y> layout)
        gib = "\n".join([
            "[GAMEBLACKNAME=김진휘]",
            "[GAMEWHITENAME=신진서]",
            "[GAMERESULT=W+R]",
            "[GAMEKOMI=6.5]",
            "STO 0 1 1 15 3",
            "STO 0 2 2 3 3",
            "STO 0 3 1 15 15",
            "STO 0 4 2 3 15",
        ])
        add_entry("edge_tygem.gib", gib.encode("euc-kr"), expected={
            "pb": "김진휘", "pw": "신진서", "moves": 4, "initial_player": "B"
        })
        # 5h. Synthetic positional Cyberoro .ngf (1-based 'B'..'T' coords)
        ngf = "\n".join([
            "Cyberoro Test Event",
            "19",
            "李昌镐 9段",
            "曹薰铉 9段",
            "Seoul",
            "0",
            "6.5",
            "20010512",
            "B+R",
            "4",
            "PM01BQD",
            "PM02WEE",
            "PM03BQQ",
            "PM04WEQ",
        ])
        add_entry("edge_cyberoro.ngf", ngf.encode("gb18030"), expected={
            "moves": 4, "initial_player": "B"
        })

        # 6. Randomized batch of 25 games in mixed encodings (seeded)
        enc_pool = [
            ("utf-8", None, False),
            ("utf-8-bom", "UTF-8", False),
            ("gb18030", "gb2312", False),
            ("gb18030", None, False),
            ("gb18030", "gbk", True),
            ("big5", "big5", False),
            ("shift_jis", "shift_jis", False),
            ("euc-kr", "euc-kr", False),
        ]
        for i in range(25):
            enc_name, ca_lbl, ca_after = rng.choice(enc_pool)
            pb_base, pw_base, gn_base, cm_base = rng.choice(cn_samples)
            if enc_name == "big5":
                pb, pw, gn, cm = "張栩", "周俊勳", f"隨機測試{i:02d}", "這是一局隨機編碼測試棋譜。"
            elif enc_name == "shift_jis":
                pb, pw, gn, cm = "井山裕太", "一力遼", f"ランダム{i:02d}", "ランダム文字コードのテスト対局。"
            elif enc_name == "euc-kr":
                pb, pw, gn, cm = "신진서", "박정환", f"무작위{i:02d}", "무작위 인코딩 테스트 대국입니다."
            else:
                pb, pw, gn, cm = pb_base, pw_base, f"{gn_base}{i:02d}", f"{cm_base} 编号{i:02d}"
            n_mvs = rng.randint(3, 12)
            # unique valid non-overlapping board moves
            coords = [f"{chr(ord('a') + x)}{chr(ord('a') + y)}" for x in range(1, 18) for y in range(1, 18)]
            chosen = rng.sample(coords, n_mvs)
            mvs = [("B" if k % 2 == 0 else "W", c) for k, c in enumerate(chosen)]
            if ca_after and ca_lbl:
                sgf = f"(;GM[1]FF[4]SZ[19]GN[{gn}]CA[{ca_lbl}]PB[{pb}]PW[{pw}]C[{cm}]" + "".join(f";{c}[{p}]" for c, p in mvs) + ")"
            else:
                sgf = _make_base_sgf(pb, pw, gn, cm, ca=ca_lbl, moves=mvs)
            if enc_name == "utf-8-bom":
                raw = b"\xef\xbb\xbf" + sgf.encode("utf-8")
            else:
                raw = sgf.encode(enc_name)
            add_entry(f"random/rand_{i:02d}_{enc_name}.sgf", raw, expected={
                "pb": pb, "pw": pw, "comment_contains": cm[:4], "moves": n_mvs, "initial_player": "B"
            })

        # 7. Nested ZIP with GB18030 flagless Chinese filename + flagless UTF-8 filename + macOS junk!
        nbuf = io.BytesIO()
        with zipfile.ZipFile(nbuf, "w", compression=zipfile.ZIP_DEFLATED) as nz:
            gbk_entry_name = "棋圣战/第一局_柯洁对申真谞.sgf"
            zi_gbk = zipfile.ZipInfo("placeholder")
            zi_gbk.flag_bits &= ~0x800
            zi_gbk.filename = gbk_entry_name.encode("gb18030").decode("cp437")
            zi_gbk.compress_type = zipfile.ZIP_DEFLATED
            nz.writestr(zi_gbk, _make_base_sgf("柯洁", "申真谞", "嵌套GBK名ZIP", "嵌套ZIP中GBK文件名解码成功。", ca="gb2312").encode("gb18030"))

            utf8_entry_name = "名局选/无标记UTF8文件名.sgf"
            zi_u8 = zipfile.ZipInfo("placeholder")
            zi_u8.flag_bits &= ~0x800
            zi_u8.filename = utf8_entry_name.encode("utf-8").decode("cp437")
            zi_u8.compress_type = zipfile.ZIP_DEFLATED
            nz.writestr(zi_u8, _make_base_sgf("常昊", "古力", "嵌套无标UTF8", "无0x800标志的UTF8文件名解码成功。", ca="UTF-8").encode("utf-8"))

            nz.writestr("__MACOSX/._junk.sgf", b"\x00\x05\x16\x07junk")

        zi_nested = zipfile.ZipInfo("nested_gbk_pack.zip")
        zi_nested.flag_bits |= 0x800
        zi_nested.compress_type = zipfile.ZIP_DEFLATED
        zf.writestr(zi_nested, nbuf.getvalue())
        cases.append({
            "entry": "nested_gbk_pack.zip::棋圣战/第一局_柯洁对申真谞.sgf",
            "expect_ignore": False, "pb": "柯洁", "pw": "申真谞", "comment_contains": "GBK文件名", "moves": 4, "initial_player": "B"
        })
        cases.append({
            "entry": "nested_gbk_pack.zip::名局选/无标记UTF8文件名.sgf",
            "expect_ignore": False, "pb": "常昊", "pw": "古力", "comment_contains": "UTF8文件名", "moves": 4, "initial_player": "B"
        })

    manifest = {
        "seed": seed,
        "total_cases": len(cases),
        "expected_games": sum(
            c.get("multi_tree_count", 1) for c in cases if not c.get("expect_ignore")
        ),
        "cases": cases,
    }
    out_manifest.write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"Generated fixture: {out_zip} ({out_zip.stat().st_size} bytes), {len(cases)} entries -> {manifest['expected_games']} expected games")


# ---------------------------------------------------------------------------
# CLI
# ---------------------------------------------------------------------------

def main() -> int:
    ap = argparse.ArgumentParser(description="LanKe Go Pack Preprocessor & Multi-Encoding Fixture Generator")
    sub = ap.add_subparsers(dest="cmd", required=True)

    p_prep = sub.add_parser("prepare", help="Clean and pack dist/go_packs into dist/prepared_packs")
    p_prep.add_argument("--src", type=Path, default=Path("dist/go_packs"))
    p_prep.add_argument("--out", type=Path, default=Path("dist/prepared_packs"))

    p_fix = sub.add_parser("gen-encoding-fixture", help="Generate randomized multi-encoding ZIP test fixture")
    p_fix.add_argument("--src", type=Path, default=Path("dist/prepared_packs"))
    p_fix.add_argument("--out", type=Path, default=Path("dist/prepared_packs/encoding_stress_fixture.zip"))
    p_fix.add_argument("--manifest", type=Path, default=Path("dist/prepared_packs/encoding_stress_manifest.json"))
    p_fix.add_argument("--seed", type=int, default=42)

    args = ap.parse_args()
    if args.cmd == "prepare":
        cmd_prepare(args.src, args.out)
    elif args.cmd == "gen-encoding-fixture":
        cmd_gen_fixture(args.out, args.manifest, args.seed)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
