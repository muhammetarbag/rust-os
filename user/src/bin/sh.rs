#![no_std]
#![no_main]

//! Kabuk. Komut satırı ve betik dili (bellek ayırıcı olmadığından her şey sabit boyutlu dizilerle):
//!   - boru (`a | b`), yönlendirme (`< > >>`), arka plan (`&`), `;`, `&&`, `||`, `#` yorum
//!   - tırnaklar (`'..'`, `".."`, `\x`), `$DEĞİŞKEN`, `${DEĞİŞKEN}`, `$?`, `$#`, `$$`, `$0`-`$9`, `$@`, `$(komut)`, `*` `?` `[..]` glob
//!   - `NAME=değer`, `export`, `unset`, `shift`, `read`, `test` / `[ ]`, `true`, `false`, `:`
//!   - `if/elif/else/fi`, `while/until/do/done`, `for x in ...; do ...; done`, `break`, `continue`
//!   - `sh dosya [argümanlar]`, `sh -c 'komut'`, `#!/bin/sh` ile başlayan dosyalar doğrudan çalıştırılabilir
//!   - iş denetimi: `jobs`, `fg`, `bg`, Ctrl-C, Ctrl-Z (yalnızca etkileşimli kabukta)
//! Ayrıntı ve sınırlar: `docs/notes/m22-kabuk-betikleri.md`.

use userland::{
    O_APPEND, O_CREAT, O_RDONLY, O_TRUNC, O_WRONLY, SIGCONT, StaticBuf, Stat, WUNTRACED, chdir, close, dup2, entry, exec, exit, fork, getcwd, getpid, kill, open, pipe, print, println, read,
    read_to_end, readdir, setpgid, stat, tcsetpgrp, wait4_raw, waitpid, waitpid_nohang,
};

const MAX_TOKENS: usize = 160;
const MAX_STAGES: usize = 6;
const MAX_ARGV: usize = 96;
const MAX_JOBS: usize = 8;
const JOB_TEXT: usize = 48;
const MAX_ITEMS: usize = 512;
const MAX_PIECES: usize = 24;
const ARENA_BYTES: usize = 12 * 1024;
const WORD_MAX: usize = 512;
const MAX_VARS: usize = 48;
const NAME_MAX: usize = 24;
const VALUE_MAX: usize = 192;
const POSITIONAL: usize = 9;
const POSITIONAL_MAX: usize = 96;
const SCRIPT_BYTES: usize = 32 * 1024;
const LINE_BYTES: usize = 8 * 1024;
const SUBST_MAX: usize = 4096;

static SCRIPT: StaticBuf<SCRIPT_BYTES> = StaticBuf::new();
static LINE: StaticBuf<LINE_BYTES> = StaticBuf::new();

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Word,
    Pipe,
    Input,
    Output,
    Append,
}

#[derive(Clone, Copy, PartialEq)]
enum ItemKind {
    Simple,
    If,
    Elif,
    Then,
    Else,
    Fi,
    While,
    Until,
    Do,
    Done,
    For,
}

/// Betiğin bir "komut parçası": `;` ya da satır sonuyla ayrılmış ve anahtar sözcüğü ayıklanmış metin aralığı.
#[derive(Clone, Copy)]
struct Item {
    kind: ItemKind,
    start: usize,
    end: usize,
}

impl Item {
    const EMPTY: Self = Self { kind: ItemKind::Simple, start: 0, end: 0 };
}

#[derive(Clone, Copy, PartialEq)]
enum Flow {
    Run,
    Break(u32),
    Continue(u32),
    Exit(i32),
}

#[derive(Clone, Copy, PartialEq)]
enum Conn {
    End,
    And,
    Or,
    Background,
}

#[derive(Clone, Copy)]
struct Piece {
    start: usize,
    end: usize,
    conn: Conn,
}

/// Arka planda çalışan bir boru hattı.
#[derive(Clone, Copy)]
struct Job {
    active: bool,
    number: u32,
    group: u64,
    pids: [u64; MAX_STAGES],
    finished: [bool; MAX_STAGES],
    count: usize,
    /// Son aşamanın çıkış kodu (boru hattının kodu).
    last_code: i64,
    /// Ctrl-Z ile durduruldu (`bg` ya da `fg` ile devam ettirilir).
    stopped: bool,
    text: [u8; JOB_TEXT],
    text_length: usize,
}

impl Job {
    const EMPTY: Self = Self {
        active: false,
        number: 0,
        group: 0,
        pids: [0; MAX_STAGES],
        finished: [false; MAX_STAGES],
        count: 0,
        last_code: 0,
        stopped: false,
        text: [0; JOB_TEXT],
        text_length: 0,
    };

    fn text(&self) -> &str {
        core::str::from_utf8(&self.text[..self.text_length]).unwrap_or("?")
    }
}

#[derive(Clone, Copy)]
struct Token {
    kind: Kind,
    start: usize,
    end: usize,
}

const EMPTY_TOKEN: Token = Token { kind: Kind::Word, start: 0, end: 0 };

#[derive(Clone, Copy)]
struct Stage<'a> {
    argv: [&'a str; MAX_ARGV],
    argc: usize,
    input: Option<&'a str>,
    /// (dosya, ekleme kipi mi)
    output: Option<(&'a str, bool)>,
}

impl<'a> Stage<'a> {
    const EMPTY: Self = Self {
        argv: [""; MAX_ARGV],
        argc: 0,
        input: None,
        output: None,
    };
}

#[derive(Clone, Copy)]
struct Var {
    used: bool,
    name: [u8; NAME_MAX],
    name_len: usize,
    value: [u8; VALUE_MAX],
    value_len: usize,
}

impl Var {
    const EMPTY: Self = Self { used: false, name: [0; NAME_MAX], name_len: 0, value: [0; VALUE_MAX], value_len: 0 };
}

// ---- sözcük ayırma ----

fn is_blank(byte: u8) -> bool {
    byte == b' ' || byte == b'\t'
}

fn is_operator(byte: u8) -> bool {
    matches!(byte, b'|' | b'<' | b'>')
}

fn is_name_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Tırnak, `\` kaçışı ve `$( )` bilinçli tarama. `visit(indeks, bayt)` yalnızca "düz" baytlar (tırnak, kaçış ve parantez dışı)
/// için çağrılır; tüketilen bayt sayısını döndürür (0 = dur). Dönen: tarama bitince tırnak ya da parantez açık kaldı mı?
fn scan_plain(line: &[u8], mut visit: impl FnMut(usize, u8) -> usize) -> bool {
    let (mut single, mut double, mut paren) = (false, false, 0u32);
    let mut index = 0;
    while index < line.len() {
        let byte = line[index];
        if paren > 0 {
            if byte == b'(' {
                paren += 1;
            } else if byte == b')' {
                paren -= 1;
            }
            index += 1;
            continue;
        }
        if single {
            if byte == b'\'' {
                single = false;
            }
            index += 1;
            continue;
        }
        if byte == b'\\' {
            index += 2;
            continue;
        }
        if byte == b'$' && line.get(index + 1) == Some(&b'(') {
            paren = 1;
            index += 2;
            continue;
        }
        if double {
            if byte == b'"' {
                double = false;
            }
            index += 1;
            continue;
        }
        if byte == b'\'' {
            single = true;
            index += 1;
            continue;
        }
        if byte == b'"' {
            double = true;
            index += 1;
            continue;
        }
        let used = visit(index, byte);
        if used == 0 {
            return false;
        }
        index += used;
    }
    single || double || paren > 0
}

fn trim(text: &[u8]) -> &[u8] {
    let mut start = 0;
    let mut end = text.len();
    while start < end && matches!(text[start], b' ' | b'\t' | b'\n' | b'\r') {
        start += 1;
    }
    while end > start && matches!(text[end - 1], b' ' | b'\t' | b'\n' | b'\r') {
        end -= 1;
    }
    &text[start..end]
}

fn push_item(items: &mut [Item; MAX_ITEMS], count: &mut usize, kind: ItemKind, start: usize, end: usize) -> Result<(), &'static str> {
    if *count == MAX_ITEMS {
        return Err("betik cok uzun");
    }
    items[*count] = Item { kind, start, end };
    *count += 1;
    Ok(())
}

/// `text[start..end]` bir komut parçasını anahtar sözcüğüne göre öğelere ayırır.
fn classify(text: &[u8], mut start: usize, end: usize, items: &mut [Item; MAX_ITEMS], count: &mut usize) -> Result<(), &'static str> {
    loop {
        while start < end && matches!(text[start], b' ' | b'\t' | b'\r') {
            start += 1;
        }
        if start >= end {
            return Ok(());
        }
        let mut word_end = start;
        while word_end < end && !matches!(text[word_end], b' ' | b'\t' | b'\r') {
            word_end += 1;
        }
        let kind = match &text[start..word_end] {
            b"if" => ItemKind::If,
            b"elif" => ItemKind::Elif,
            b"while" => ItemKind::While,
            b"until" => ItemKind::Until,
            b"then" => ItemKind::Then,
            b"else" => ItemKind::Else,
            b"do" => ItemKind::Do,
            b"fi" => ItemKind::Fi,
            b"done" => ItemKind::Done,
            b"for" => ItemKind::For,
            _ => ItemKind::Simple,
        };
        match kind {
            ItemKind::Simple => return push_item(items, count, ItemKind::Simple, start, end),
            ItemKind::If | ItemKind::Elif | ItemKind::While | ItemKind::Until | ItemKind::For => {
                return push_item(items, count, kind, word_end, end);
            }
            ItemKind::Fi | ItemKind::Done => return push_item(items, count, kind, start, word_end),
            ItemKind::Then | ItemKind::Else | ItemKind::Do => {
                push_item(items, count, kind, start, word_end)?;
                start = word_end;
            }
        }
    }
}

/// Betik metnini öğelere böler. Dönen: (öğe sayısı, tırnak/parantez açık kaldı mı).
fn parse_script(text: &[u8], items: &mut [Item; MAX_ITEMS]) -> Result<(usize, bool), &'static str> {
    let mut count = 0;
    let mut segment_start = 0;
    let mut failure = None;
    let incomplete = scan_plain(text, |index, byte| match byte {
        b'#' if index == 0 || matches!(text[index - 1], b' ' | b'\t' | b'\n' | b';') => {
            let rest = &text[index..];
            rest.iter().position(|&byte| byte == b'\n').unwrap_or(rest.len()).max(1)
        }
        b';' | b'\n' => {
            if let Err(message) = classify(text, segment_start, index, items, &mut count) {
                failure = Some(message);
                return 0;
            }
            segment_start = index + 1;
            1
        }
        _ => 1,
    });
    if let Some(message) = failure {
        return Err(message);
    }
    if !incomplete {
        classify(text, segment_start, text.len(), items, &mut count)?;
    }
    Ok((count, incomplete))
}

/// Açık kalan `if`/`while`/`until`/`for` sayısı.
fn open_depth(items: &[Item]) -> i32 {
    items
        .iter()
        .map(|item| match item.kind {
            ItemKind::If | ItemKind::While | ItemKind::Until | ItemKind::For => 1,
            ItemKind::Fi | ItemKind::Done => -1,
            _ => 0,
        })
        .sum()
}

/// `from..end` arasında, iç içe bloklara girmeden (derinlik 0), istenen türlerden ilkinin indeksi.
fn find(items: &[Item], from: usize, end: usize, want: &[ItemKind]) -> Option<usize> {
    let mut depth = 0;
    for (index, item) in items.iter().enumerate().take(end).skip(from) {
        if depth == 0 && want.contains(&item.kind) {
            return Some(index);
        }
        match item.kind {
            ItemKind::If | ItemKind::While | ItemKind::Until | ItemKind::For => depth += 1,
            ItemKind::Fi | ItemKind::Done => {
                if depth == 0 {
                    return None;
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    None
}

/// Bir sözcüğün sonunu bulur (tırnak, kaçış ve `$( )` bilinçli).
fn word_end(line: &[u8], start: usize) -> Result<usize, &'static str> {
    let (mut single, mut double, mut paren) = (false, false, 0u32);
    let mut index = start;
    while index < line.len() {
        let byte = line[index];
        if paren > 0 {
            if byte == b'(' {
                paren += 1;
            } else if byte == b')' {
                paren -= 1;
            }
            index += 1;
            continue;
        }
        if single {
            if byte == b'\'' {
                single = false;
            }
            index += 1;
            continue;
        }
        if byte == b'\\' {
            index += 2;
            continue;
        }
        if byte == b'$' && line.get(index + 1) == Some(&b'(') {
            paren = 1;
            index += 2;
            continue;
        }
        if double {
            if byte == b'"' {
                double = false;
            }
            index += 1;
            continue;
        }
        if byte == b'\'' {
            single = true;
        } else if byte == b'"' {
            double = true;
        } else if is_blank(byte) || is_operator(byte) {
            break;
        }
        index += 1;
    }
    if single || double || paren > 0 {
        return Err("tirnak ya da parantez kapanmadi");
    }
    Ok(index.min(line.len()))
}

/// Satırı ham sözcüklere ve işleçlere böler. Sözcükler satırdaki aralıklarla temsil edilir (tırnaklar hâlâ içinde).
fn tokenize(line: &[u8], tokens: &mut [Token; MAX_TOKENS]) -> Result<usize, &'static str> {
    let mut count = 0;
    let mut index = 0;
    while index < line.len() {
        let byte = line[index];
        if is_blank(byte) || byte == b'\r' || byte == b'\n' {
            index += 1;
            continue;
        }
        if byte == b'#' {
            break;
        }
        if count == MAX_TOKENS {
            return Err("cok fazla sozcuk");
        }
        if is_operator(byte) {
            let (kind, length) = match byte {
                b'|' => (Kind::Pipe, 1),
                b'<' => (Kind::Input, 1),
                _ if line.get(index + 1) == Some(&b'>') => (Kind::Append, 2),
                _ => (Kind::Output, 1),
            };
            tokens[count] = Token { kind, start: index, end: index + length };
            index += length;
        } else {
            let end = word_end(line, index)?;
            tokens[count] = Token { kind: Kind::Word, start: index, end };
            index = end;
        }
        count += 1;
    }
    Ok(count)
}

/// `&&`, `||` ve `&` ile boru hatlarına böler.
fn split_andor(text: &[u8], pieces: &mut [Piece; MAX_PIECES]) -> Result<usize, &'static str> {
    let mut count = 0;
    let mut start = 0;
    let mut failure = None;
    let incomplete = scan_plain(text, |index, byte| {
        let conn = match (byte, text.get(index + 1)) {
            (b'&', Some(b'&')) => Some((Conn::And, 2)),
            (b'|', Some(b'|')) => Some((Conn::Or, 2)),
            (b'|', _) => return 1, // boru: boru hattının parçası
            (b'&', _) => Some((Conn::Background, 1)),
            _ => None,
        };
        let Some((conn, length)) = conn else {
            return 1;
        };
        if count == MAX_PIECES {
            failure = Some("cok fazla komut");
            return 0;
        }
        pieces[count] = Piece { start, end: index, conn };
        count += 1;
        start = index + length;
        length
    });
    if let Some(message) = failure {
        return Err(message);
    }
    if incomplete {
        return Err("tirnak ya da parantez kapanmadi");
    }
    if start < text.len() && !trim(&text[start..]).is_empty() {
        if count == MAX_PIECES {
            return Err("cok fazla komut");
        }
        pieces[count] = Piece { start, end: text.len(), conn: Conn::End };
        count += 1;
    }
    Ok(count)
}

// ---- genişletme ----

/// Genişletilmiş sözcüklerin ve işleçlerin yazıldığı alan.
struct Arena {
    buf: [u8; ARENA_BYTES],
    len: usize,
    tokens: [Token; MAX_TOKENS],
    count: usize,
}

impl Arena {
    fn new() -> Self {
        Self { buf: [0; ARENA_BYTES], len: 0, tokens: [EMPTY_TOKEN; MAX_TOKENS], count: 0 }
    }

    fn reset(&mut self) {
        self.len = 0;
        self.count = 0;
    }

    fn push(&mut self, kind: Kind, bytes: &[u8]) -> Result<(), &'static str> {
        if self.count == MAX_TOKENS || self.len + bytes.len() > ARENA_BYTES {
            return Err("genisletme cok buyuk");
        }
        self.buf[self.len..self.len + bytes.len()].copy_from_slice(bytes);
        self.tokens[self.count] = Token { kind, start: self.len, end: self.len + bytes.len() };
        self.len += bytes.len();
        self.count += 1;
        Ok(())
    }

    fn word(&self, index: usize) -> &[u8] {
        let token = self.tokens[index];
        &self.buf[token.start..token.end]
    }
}

/// Üzerinde çalışılan sözcük: değeri ve glob deseni (kaçışlı).
struct WordBuf {
    cur: [u8; WORD_MAX],
    len: usize,
    pat: [u8; WORD_MAX * 2],
    pat_len: usize,
    started: bool,
    glob: bool,
}

impl WordBuf {
    fn new() -> Self {
        Self { cur: [0; WORD_MAX], len: 0, pat: [0; WORD_MAX * 2], pat_len: 0, started: false, glob: false }
    }

    fn put(&mut self, byte: u8, escape_in_pattern: bool) -> Result<(), &'static str> {
        if self.len == WORD_MAX || self.pat_len + 2 > self.pat.len() {
            return Err("sozcuk cok uzun");
        }
        self.cur[self.len] = byte;
        self.len += 1;
        if escape_in_pattern {
            self.pat[self.pat_len] = b'\\';
            self.pat_len += 1;
        }
        self.pat[self.pat_len] = byte;
        self.pat_len += 1;
        self.started = true;
        Ok(())
    }

    /// Düz karakter (tırnaklı ya da değil): desende glob özel karakterleri kaçışlanır.
    fn lit(&mut self, byte: u8) -> Result<(), &'static str> {
        self.put(byte, matches!(byte, b'*' | b'?' | b'[' | b'\\'))
    }

    /// Tırnaksız glob özel karakteri.
    fn meta(&mut self, byte: u8) -> Result<(), &'static str> {
        self.glob = true;
        self.put(byte, false)
    }

    /// Sözcüğü bitirir: glob varsa eşleşen dosyalara genişletir, yoksa olduğu gibi ekler.
    fn flush(&mut self, arena: &mut Arena, allow_glob: bool) -> Result<(), &'static str> {
        if !self.started {
            return Ok(());
        }
        let matched = if self.glob && allow_glob { glob_expand(&self.pat[..self.pat_len], arena)? } else { 0 };
        if matched == 0 {
            arena.push(Kind::Word, &self.cur[..self.len])?;
        }
        self.len = 0;
        self.pat_len = 0;
        self.started = false;
        self.glob = false;
        Ok(())
    }
}

fn glob_match(pat: &[u8], name: &[u8]) -> bool {
    match_from(pat, 0, name, 0)
}

fn match_from(pat: &[u8], mut pi: usize, name: &[u8], mut ni: usize) -> bool {
    loop {
        if pi == pat.len() {
            return ni == name.len();
        }
        match pat[pi] {
            b'*' => {
                while pi < pat.len() && pat[pi] == b'*' {
                    pi += 1;
                }
                if pi == pat.len() {
                    return true;
                }
                return (ni..=name.len()).any(|k| match_from(pat, pi, name, k));
            }
            b'?' => {
                if ni == name.len() {
                    return false;
                }
                pi += 1;
                ni += 1;
            }
            b'[' => {
                if ni == name.len() {
                    return false;
                }
                let mut j = pi + 1;
                let negate = matches!(pat.get(j), Some(b'!') | Some(b'^'));
                if negate {
                    j += 1;
                }
                let mut matched = false;
                let mut first = true;
                while j < pat.len() && (pat[j] != b']' || first) {
                    first = false;
                    let low = pat[j];
                    if j + 2 < pat.len() && pat[j + 1] == b'-' && pat[j + 2] != b']' {
                        if low <= name[ni] && name[ni] <= pat[j + 2] {
                            matched = true;
                        }
                        j += 3;
                    } else {
                        if low == name[ni] {
                            matched = true;
                        }
                        j += 1;
                    }
                }
                if j >= pat.len() {
                    // kapanış yok: '[' düz karakter
                    if name[ni] != b'[' {
                        return false;
                    }
                    pi += 1;
                    ni += 1;
                    continue;
                }
                if matched == negate {
                    return false;
                }
                pi = j + 1;
                ni += 1;
            }
            b'\\' => {
                pi += 1;
                if pi == pat.len() || ni == name.len() || pat[pi] != name[ni] {
                    return false;
                }
                pi += 1;
                ni += 1;
            }
            byte => {
                if ni == name.len() || byte != name[ni] {
                    return false;
                }
                pi += 1;
                ni += 1;
            }
        }
    }
}

fn has_meta(pat: &[u8]) -> bool {
    let mut index = 0;
    while index < pat.len() {
        match pat[index] {
            b'\\' => index += 1,
            b'*' | b'?' | b'[' => return true,
            _ => {}
        }
        index += 1;
    }
    false
}

fn unescape(pat: &[u8], out: &mut [u8]) -> usize {
    let mut length = 0;
    let mut index = 0;
    while index < pat.len() && length < out.len() {
        if pat[index] == b'\\' && index + 1 < pat.len() {
            index += 1;
        }
        out[length] = pat[index];
        length += 1;
        index += 1;
    }
    length
}

/// Desene uyan dosya adlarını sıralı olarak `arena`ya ekler; eklenen sayısını döndürür (dizin bileşeninde glob desteklenmez).
fn glob_expand(pat: &[u8], arena: &mut Arena) -> Result<usize, &'static str> {
    let slash = pat.iter().rposition(|&byte| byte == b'/');
    let (dir_pat, name_pat) = match slash {
        Some(position) => (&pat[..position], &pat[position + 1..]),
        None => (&pat[..0], pat),
    };
    if has_meta(dir_pat) {
        return Ok(0);
    }
    let mut dir = [0u8; 160];
    let dir_len = unescape(dir_pat, &mut dir);
    let dir_text = if slash.is_none() {
        "."
    } else if dir_len == 0 {
        "/"
    } else {
        core::str::from_utf8(&dir[..dir_len]).map_err(|_| "gecersiz karakter")?
    };
    let fd = open(dir_text, O_RDONLY);
    if fd < 0 {
        return Ok(0);
    }
    const NAMES: usize = 128;
    const NAME_LEN: usize = 48;
    let mut names = [[0u8; NAME_LEN]; NAMES];
    let mut lengths = [0usize; NAMES];
    let mut found = 0;
    let show_hidden = name_pat.first() == Some(&b'.');
    let mut buffer = [0u8; 64];
    let mut index = 0;
    loop {
        let length = readdir(fd as u64, index, &mut buffer);
        if length <= 0 {
            break;
        }
        index += 1;
        let name = &buffer[..(length as usize).min(buffer.len())];
        if name == b"." || name == b".." || (name.first() == Some(&b'.') && !show_hidden) || name.len() > NAME_LEN {
            continue;
        }
        if glob_match(name_pat, name) && found < NAMES {
            names[found][..name.len()].copy_from_slice(name);
            lengths[found] = name.len();
            found += 1;
        }
    }
    close(fd as u64);
    // ekleme sıralaması (bayt sırası)
    for i in 1..found {
        let mut j = i;
        while j > 0 && names[j - 1][..lengths[j - 1]] > names[j][..lengths[j]] {
            names.swap(j - 1, j);
            lengths.swap(j - 1, j);
            j -= 1;
        }
    }
    for i in 0..found {
        let mut full = [0u8; 224];
        let mut length = 0;
        if slash.is_some() {
            length = unescape(dir_pat, &mut full[..160]);
            full[length] = b'/';
            length += 1;
        }
        full[length..length + lengths[i]].copy_from_slice(&names[i][..lengths[i]]);
        length += lengths[i];
        arena.push(Kind::Word, &full[..length])?;
    }
    Ok(found)
}

fn format_int(mut value: i64, buffer: &mut [u8; 24]) -> usize {
    let negative = value < 0;
    let mut digits = [0u8; 24];
    let mut count = 0;
    if value == 0 {
        digits[0] = b'0';
        count = 1;
    }
    while value != 0 {
        digits[count] = b'0' + (value % 10).unsigned_abs() as u8;
        value /= 10;
        count += 1;
    }
    let mut length = 0;
    if negative {
        buffer[0] = b'-';
        length = 1;
    }
    for index in (0..count).rev() {
        buffer[length] = digits[index];
        length += 1;
    }
    length
}

fn parse_int(text: &str) -> Option<i64> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let value = digits.bytes().fold(0i64, |value, digit| value.saturating_mul(10).saturating_add((digit - b'0') as i64));
    Some(if negative { -value } else { value })
}

fn is_assignment(word: &[u8]) -> bool {
    let Some(equals) = word.iter().position(|&byte| byte == b'=') else {
        return false;
    };
    equals > 0 && is_name_start(word[0]) && word[..equals].iter().all(|&byte| is_name_byte(byte))
}

// ---- boru hattı çalıştırma ----

/// Sözcük ve işleçleri boru hattı aşamalarına dönüştürür. Dönen: aşama sayısı.
fn parse<'a>(line: &'a [u8], tokens: &[Token], stages: &mut [Stage<'a>; MAX_STAGES]) -> Result<usize, &'static str> {
    let mut stage_count = 1;
    let mut pending: Option<Kind> = None;
    for token in tokens.iter() {
        let text = core::str::from_utf8(&line[token.start..token.end]).map_err(|_| "gecersiz karakter")?;
        let stage = &mut stages[stage_count - 1];
        match token.kind {
            Kind::Word => match pending.take() {
                Some(Kind::Input) => stage.input = Some(text),
                Some(Kind::Output) => stage.output = Some((text, false)),
                Some(Kind::Append) => stage.output = Some((text, true)),
                _ => {
                    if stage.argc == MAX_ARGV {
                        return Err("cok fazla arguman");
                    }
                    stage.argv[stage.argc] = text;
                    stage.argc += 1;
                }
            },
            Kind::Pipe => {
                if pending.is_some() || stage.argc == 0 {
                    return Err("sozdizimi hatasi: | ");
                }
                if stage_count == MAX_STAGES {
                    return Err("cok fazla boru");
                }
                stage_count += 1;
            }
            redirect => {
                if pending.is_some() {
                    return Err("sozdizimi hatasi: yonlendirme");
                }
                pending = Some(redirect);
            }
        }
    }
    if pending.is_some() || stages[stage_count - 1].argc == 0 {
        return Err(if stage_count > 1 || pending.is_some() { "sozdizimi hatasi: eksik komut" } else { "" });
    }
    Ok(stage_count)
}

/// Komut adında `/` yoksa `/bin/` altında aranır.
fn command_path<'a>(name: &'a str, buffer: &'a mut [u8; 128]) -> &'a str {
    if name.contains('/') || name.len() + 5 > buffer.len() {
        return name;
    }
    buffer[..5].copy_from_slice(b"/bin/");
    buffer[5..5 + name.len()].copy_from_slice(name.as_bytes());
    core::str::from_utf8(&buffer[..5 + name.len()]).unwrap_or(name)
}

fn run_child(stage: &Stage, previous_read: i32, pipe_fds: [i32; 2], last: bool, detach_input: bool) -> ! {
    if previous_read >= 0 {
        dup2(previous_read as u64, 0);
        close(previous_read as u64);
    } else if detach_input && stage.input.is_none() {
        // Arka plan işi terminal girişini kapmasın: stdin /dev/null olur.
        let fd = open("/dev/null", O_RDONLY);
        if fd >= 0 {
            dup2(fd as u64, 0);
            close(fd as u64);
        }
    }
    if !last {
        dup2(pipe_fds[1] as u64, 1);
        close(pipe_fds[0] as u64);
        close(pipe_fds[1] as u64);
    }
    if let Some(path) = stage.input {
        let fd = open(path, O_RDONLY);
        if fd < 0 {
            println!("sh: {}: acilamadi ({})", path, fd);
            exit(1);
        }
        dup2(fd as u64, 0);
        close(fd as u64);
    }
    if let Some((path, append)) = stage.output {
        let fd = open(path, O_WRONLY | O_CREAT | if append { O_APPEND } else { O_TRUNC });
        if fd < 0 {
            println!("sh: {}: acilamadi ({})", path, fd);
            exit(1);
        }
        dup2(fd as u64, 1);
        close(fd as u64);
    }
    let mut buffer = [0u8; 128];
    let path = command_path(stage.argv[0], &mut buffer);
    exec(path, &stage.argv[..stage.argc]);
    println!("sh: komut bulunamadi: {}", stage.argv[0]);
    exit(127)
}

/// Boru hattını başlatır. Dönen: (süreç grubu, süreç kimlikleri, başlatılan sayısı).
fn launch(stages: &[Stage], background: bool, interactive: bool) -> (u64, [u64; MAX_STAGES], usize) {
    let mut pids = [0u64; MAX_STAGES];
    let mut launched = 0;
    let mut previous_read: i32 = -1;
    // Etkileşimli kabukta boru hattının tüm süreçleri tek bir süreç grubunda toplanır (ilk çocuk lider olur); Ctrl-C bu gruba gider.
    // Betikte süreçler betiğin grubunda kalır (Ctrl-C hepsine gider).
    let mut group: u64 = 0;

    for (index, stage) in stages.iter().enumerate() {
        let last = index + 1 == stages.len();
        let mut pipe_fds = [-1i32; 2];
        if !last && pipe(&mut pipe_fds) < 0 {
            println!("sh: pipe olusturulamadi");
            break;
        }
        let pid = fork();
        if pid < 0 {
            println!("sh: fork basarisiz ({})", pid);
            break;
        }
        if pid == 0 {
            if interactive {
                setpgid(0, group);
            }
            run_child(stage, previous_read, pipe_fds, last, background && index == 0);
        }
        if launched == 0 {
            group = pid as u64;
        }
        if interactive {
            setpgid(pid as u64, group); // yarış olmasın diye ebeveyn de ayarlar (tekrar etkisiz)
        }
        pids[launched] = pid as u64;
        launched += 1;

        if previous_read >= 0 {
            close(previous_read as u64);
        }
        if last {
            previous_read = -1;
        } else {
            close(pipe_fds[1] as u64);
            previous_read = pipe_fds[0];
        }
    }
    if previous_read >= 0 {
        close(previous_read as u64);
    }
    (group, pids, launched)
}

/// Ön plana alınan boru hattını bekler. Etkileşimli kabukta Ctrl-C ve Ctrl-Z bu gruba gider, bitince terminal yeniden kabuğa döner.
/// Dönen: (Ctrl-Z ile durduruldu mu, son aşamanın çıkış kodu).
fn wait_foreground(group: u64, pids: &[u64], finished: &[bool], interactive: bool) -> (bool, i32) {
    if interactive {
        tcsetpgrp(group);
    }
    let mut stopped = false;
    let mut last_code = 0;
    for (index, &pid) in pids.iter().enumerate() {
        if finished[index] {
            continue;
        }
        let (result, status) = wait4_raw(pid as i64, if interactive { WUNTRACED } else { 0 });
        if result < 0 {
            continue;
        }
        if status & 0xFF == 0x7f {
            stopped = true;
            break;
        }
        // Sinyalle ölen süreç: 128 + sinyal (düşük 7 bit sinyal numarası)
        let code = if status & 0x7F != 0 { 128 + (status & 0x7F) } else { (status >> 8) & 0xFF };
        last_code = code;
        if code > 0 && interactive {
            println!("[cikis kodu {}]", code);
        }
    }
    if interactive {
        tcsetpgrp(0); // istem beklerken Ctrl-C yalnızca satırı iptal eder, kabuğu öldürmez
    }
    (stopped, last_code)
}

/// İş tablosuna yeni bir iş koyar ve numarasını döndürür (tablo doluysa `None`).
fn add_job(jobs: &mut [Job; MAX_JOBS], number: u32, group: u64, pids: [u64; MAX_STAGES], count: usize, input: &[u8], stopped: bool, background: bool) -> Option<u32> {
    let job = jobs.iter_mut().find(|job| !job.active)?;
    let input = trim(input);
    let mut text = [0u8; JOB_TEXT];
    // Arka plan işleri komut satırındaki gibi " &" ile gösterilir
    let room = if background { JOB_TEXT - 2 } else { JOB_TEXT };
    let mut text_length = input.len().min(room);
    text[..text_length].copy_from_slice(&input[..text_length]);
    if background {
        text[text_length..text_length + 2].copy_from_slice(b" &");
        text_length += 2;
    }
    *job = Job {
        active: true,
        number,
        group,
        pids,
        finished: [false; MAX_STAGES],
        count,
        last_code: 0,
        stopped,
        text,
        text_length,
    };
    Some(number)
}

/// Bitmiş arka plan işlerini toplar ve bildirir (her istemden önce çağrılır).
fn reap_jobs(jobs: &mut [Job; MAX_JOBS]) {
    for job in jobs.iter_mut().filter(|job| job.active) {
        for index in 0..job.count {
            if job.finished[index] {
                continue;
            }
            if let Some(code) = waitpid_nohang(job.pids[index]) {
                job.finished[index] = true;
                if index + 1 == job.count {
                    job.last_code = code;
                }
            }
        }
        if job.finished[..job.count].iter().all(|&done| done) {
            if job.last_code == 0 {
                println!("[{}] Bitti   {}", job.number, job.text());
            } else {
                println!("[{}] Bitti (cikis kodu {})   {}", job.number, job.last_code, job.text());
            }
            job.active = false;
        }
    }
}

/// `fg [numara]`: işi ön plana alıp bitmesini bekler. Numara yoksa en son iş.
fn foreground_job(jobs: &mut [Job; MAX_JOBS], wanted: Option<u32>) -> i32 {
    let found = jobs.iter_mut().filter(|job| job.active && wanted.is_none_or(|number| number == job.number)).max_by_key(|job| job.number);
    let Some(job) = found else {
        println!("sh: fg: boyle bir is yok");
        return 1;
    };
    println!("{}", job.text());
    let (group, pids, finished, count) = (job.group, job.pids, job.finished, job.count);
    if job.stopped {
        kill(-(group as i64), SIGCONT);
        job.stopped = false;
    }
    let (stopped, code) = wait_foreground(group, &pids[..count], &finished[..count], true);
    if stopped {
        job.stopped = true;
        println!("[{}] Durduruldu   {}", job.number, job.text());
        148
    } else {
        job.active = false;
        code
    }
}

/// `bg [numara]`: durdurulmuş işi arka planda devam ettirir. Numara yoksa en son durdurulan iş.
fn background_job(jobs: &mut [Job; MAX_JOBS], wanted: Option<u32>) -> i32 {
    let found = jobs.iter_mut().filter(|job| job.active && job.stopped && wanted.is_none_or(|number| number == job.number)).max_by_key(|job| job.number);
    let Some(job) = found else {
        println!("sh: bg: durdurulmus is yok");
        return 1;
    };
    kill(-(job.group as i64), SIGCONT);
    job.stopped = false;
    println!("[{}] {} &", job.number, job.text());
    0
}

fn parse_number(text: &str) -> i32 {
    text.bytes().filter(u8::is_ascii_digit).fold(0, |value, digit| value * 10 + (digit - b'0') as i32)
}

fn print_prompt() {
    let mut cwd = [0u8; 128];
    let length = getcwd(&mut cwd);
    let cwd = if length > 0 { core::str::from_utf8(&cwd[..length as usize]).unwrap_or("?") } else { "?" };
    print!("sh:{}$ ", cwd);
}

// ---- test / [ ----

fn file_test(operator: &str, path: &str) -> Option<bool> {
    let mut info = Stat::default();
    let exists = stat(path, &mut info) == 0;
    Some(match operator {
        "-e" | "-r" | "-w" | "-x" => exists,
        "-f" => exists && info.is_file(),
        "-d" => exists && info.is_dir(),
        "-s" => exists && info.size > 0,
        _ => return None,
    })
}

fn eval_test(args: &[&str]) -> Result<bool, &'static str> {
    match args.len() {
        0 => Ok(false),
        1 => Ok(!args[0].is_empty()),
        2 => {
            if args[0] == "!" {
                return Ok(args[1].is_empty());
            }
            match args[0] {
                "-z" => Ok(args[1].is_empty()),
                "-n" => Ok(!args[1].is_empty()),
                operator => file_test(operator, args[1]).ok_or("test: bilinmeyen islec"),
            }
        }
        3 => {
            if args[0] == "!" {
                return eval_test(&args[1..]).map(|value| !value);
            }
            let (left, operator, right) = (args[0], args[1], args[2]);
            match operator {
                "=" | "==" => Ok(left == right),
                "!=" => Ok(left != right),
                "-eq" | "-ne" | "-lt" | "-le" | "-gt" | "-ge" => {
                    let (Some(a), Some(b)) = (parse_int(left), parse_int(right)) else {
                        return Err("test: tam sayi bekleniyordu");
                    };
                    Ok(match operator {
                        "-eq" => a == b,
                        "-ne" => a != b,
                        "-lt" => a < b,
                        "-le" => a <= b,
                        "-gt" => a > b,
                        _ => a >= b,
                    })
                }
                _ => Err("test: bilinmeyen islec"),
            }
        }
        _ => {
            if args[0] == "!" {
                return eval_test(&args[1..]).map(|value| !value);
            }
            Err("test: cok fazla arguman")
        }
    }
}

// ---- kabuk durumu ----

struct Shell {
    interactive: bool,
    jobs: [Job; MAX_JOBS],
    next_job: u32,
    vars: [Var; MAX_VARS],
    status: i32,
    flow: Flow,
    script_name: [u8; POSITIONAL_MAX],
    script_name_len: usize,
    positional: [[u8; POSITIONAL_MAX]; POSITIONAL],
    positional_len: [usize; POSITIONAL],
    positional_count: usize,
}

impl Shell {
    fn new(interactive: bool) -> Self {
        Self {
            interactive,
            jobs: [Job::EMPTY; MAX_JOBS],
            next_job: 1,
            vars: [Var::EMPTY; MAX_VARS],
            status: 0,
            flow: Flow::Run,
            script_name: [0; POSITIONAL_MAX],
            script_name_len: 0,
            positional: [[0; POSITIONAL_MAX]; POSITIONAL],
            positional_len: [0; POSITIONAL],
            positional_count: 0,
        }
    }

    fn set_script(&mut self, name: &str, args: &[&str]) {
        let length = name.len().min(POSITIONAL_MAX);
        self.script_name[..length].copy_from_slice(&name.as_bytes()[..length]);
        self.script_name_len = length;
        self.positional_count = args.len().min(POSITIONAL);
        for (index, arg) in args.iter().take(POSITIONAL).enumerate() {
            let length = arg.len().min(POSITIONAL_MAX);
            self.positional[index][..length].copy_from_slice(&arg.as_bytes()[..length]);
            self.positional_len[index] = length;
        }
    }

    fn find_var(&self, name: &[u8]) -> Option<usize> {
        self.vars.iter().position(|var| var.used && &var.name[..var.name_len] == name)
    }

    fn get_var(&self, name: &[u8], out: &mut [u8]) -> usize {
        match self.find_var(name) {
            Some(index) => {
                let var = &self.vars[index];
                let length = var.value_len.min(out.len());
                out[..length].copy_from_slice(&var.value[..length]);
                length
            }
            None => 0,
        }
    }

    fn set_var(&mut self, name: &[u8], value: &[u8]) -> bool {
        if name.is_empty() || name.len() > NAME_MAX {
            return false;
        }
        let index = match self.find_var(name) {
            Some(index) => index,
            None => match self.vars.iter().position(|var| !var.used) {
                Some(index) => index,
                None => return false,
            },
        };
        let var = &mut self.vars[index];
        var.used = true;
        var.name[..name.len()].copy_from_slice(name);
        var.name_len = name.len();
        let length = value.len().min(VALUE_MAX);
        var.value[..length].copy_from_slice(&value[..length]);
        var.value_len = length;
        true
    }

    fn unset_var(&mut self, name: &[u8]) {
        if let Some(index) = self.find_var(name) {
            self.vars[index].used = false;
        }
    }

    /// `$(komut)`: komutu bir alt süreçte çalıştırır, çıktısını `out`a okur (sondaki satır sonları atılır). Dönen: uzunluk.
    fn substitute(&mut self, inner: &[u8], out: &mut [u8]) -> usize {
        let mut fds = [-1i32; 2];
        if pipe(&mut fds) < 0 {
            return 0;
        }
        let pid = fork();
        if pid < 0 {
            close(fds[0] as u64);
            close(fds[1] as u64);
            return 0;
        }
        if pid == 0 {
            close(fds[0] as u64);
            dup2(fds[1] as u64, 1);
            close(fds[1] as u64);
            self.interactive = false;
            let code = self.run_text(inner);
            exit(code);
        }
        close(fds[1] as u64);
        let (mut length, _) = read_to_end(fds[0] as u64, out).unwrap_or((0, true));
        close(fds[0] as u64);
        let code = waitpid(pid as u64);
        self.status = if code < 0 { 1 } else { code as i32 };
        while length > 0 && out[length - 1] == b'\n' {
            length -= 1;
        }
        length
    }

    fn emit_value(&self, word: &mut WordBuf, arena: &mut Arena, value: &[u8], quoted: bool, split: bool, glob: bool) -> Result<(), &'static str> {
        for &byte in value {
            if !quoted && split && matches!(byte, b' ' | b'\t' | b'\n') {
                word.flush(arena, glob)?;
            } else {
                word.lit(byte)?;
            }
        }
        Ok(())
    }

    /// `raw[index]` bir `$`; genişletir ve ham metinde bir sonraki indeksi döndürür.
    fn expand_dollar(&mut self, raw: &[u8], index: usize, quoted: bool, split: bool, glob: bool, word: &mut WordBuf, arena: &mut Arena) -> Result<usize, &'static str> {
        let Some(&next) = raw.get(index + 1) else {
            word.lit(b'$')?;
            return Ok(index + 1);
        };
        let mut small = [0u8; VALUE_MAX];
        match next {
            b'{' => {
                let close = raw[index + 2..].iter().position(|&byte| byte == b'}').ok_or("${...} kapanmadi")?;
                let name = &raw[index + 2..index + 2 + close];
                let length = self.get_var(name, &mut small);
                self.emit_value(word, arena, &small[..length], quoted, split, glob)?;
                Ok(index + 3 + close)
            }
            b'(' => {
                let mut depth = 0;
                let mut end = index + 1;
                while end < raw.len() {
                    match raw[end] {
                        b'(' => depth += 1,
                        b')' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    end += 1;
                }
                if end >= raw.len() {
                    return Err("$( kapanmadi");
                }
                let inner = &raw[index + 2..end];
                let mut output = [0u8; SUBST_MAX];
                let length = self.substitute(inner, &mut output);
                self.emit_value(word, arena, &output[..length], quoted, split, glob)?;
                Ok(end + 1)
            }
            b'?' => {
                let mut digits = [0u8; 24];
                let length = format_int(self.status as i64, &mut digits);
                self.emit_value(word, arena, &digits[..length], quoted, split, glob)?;
                Ok(index + 2)
            }
            b'#' => {
                let mut digits = [0u8; 24];
                let length = format_int(self.positional_count as i64, &mut digits);
                self.emit_value(word, arena, &digits[..length], quoted, split, glob)?;
                Ok(index + 2)
            }
            b'$' => {
                let mut digits = [0u8; 24];
                let length = format_int(getpid() as i64, &mut digits);
                self.emit_value(word, arena, &digits[..length], quoted, split, glob)?;
                Ok(index + 2)
            }
            b'@' | b'*' => {
                for position in 0..self.positional_count {
                    word.started = true;
                    let (value, length) = (self.positional[position], self.positional_len[position]);
                    for &byte in &value[..length] {
                        word.lit(byte)?;
                    }
                    word.flush(arena, false)?;
                }
                Ok(index + 2)
            }
            b'0'..=b'9' => {
                let position = (next - b'0') as usize;
                if position == 0 {
                    let (value, length) = (self.script_name, self.script_name_len);
                    self.emit_value(word, arena, &value[..length], quoted, split, glob)?;
                } else if position <= self.positional_count {
                    let (value, length) = (self.positional[position - 1], self.positional_len[position - 1]);
                    self.emit_value(word, arena, &value[..length], quoted, split, glob)?;
                }
                Ok(index + 2)
            }
            byte if is_name_start(byte) => {
                let mut end = index + 1;
                while end < raw.len() && is_name_byte(raw[end]) {
                    end += 1;
                }
                let length = self.get_var(&raw[index + 1..end], &mut small);
                self.emit_value(word, arena, &small[..length], quoted, split, glob)?;
                Ok(end)
            }
            _ => {
                word.lit(b'$')?;
                Ok(index + 1)
            }
        }
    }

    /// Bir ham sözcüğü (tırnaklar, değişkenler, `$( )`, glob) genişletip `arena`ya ekler. `split`: tırnaksız değişken
    /// değerleri boşluktan bölünür; `glob`: tırnaksız `* ? [` dosya adlarına genişler.
    fn expand_word(&mut self, raw: &[u8], split: bool, glob: bool, arena: &mut Arena) -> Result<(), &'static str> {
        let mut word = WordBuf::new();
        let (mut single, mut double) = (false, false);
        let mut index = 0;
        while index < raw.len() {
            let byte = raw[index];
            if single {
                if byte == b'\'' {
                    single = false;
                } else {
                    word.lit(byte)?;
                }
                index += 1;
                continue;
            }
            match byte {
                b'\'' if !double => {
                    single = true;
                    word.started = true;
                    index += 1;
                }
                b'"' => {
                    double = !double;
                    word.started = true;
                    index += 1;
                }
                b'\\' => {
                    if let Some(&escaped) = raw.get(index + 1) {
                        if double && !matches!(escaped, b'$' | b'"' | b'\\') {
                            word.lit(b'\\')?;
                        }
                        word.lit(escaped)?;
                        index += 2;
                    } else {
                        word.lit(b'\\')?;
                        index += 1;
                    }
                }
                b'$' => index = self.expand_dollar(raw, index, double, split, glob, &mut word, arena)?,
                b'*' | b'?' | b'[' if !double => {
                    word.meta(byte)?;
                    index += 1;
                }
                _ => {
                    word.lit(byte)?;
                    index += 1;
                }
            }
        }
        word.flush(arena, glob)
    }

    // ---- komut çalıştırma ----

    /// Betik metnini baştan sona çalıştırır (betik dosyası, `-c`, `$( )`). Dönen: çıkış durumu.
    fn run_text(&mut self, text: &[u8]) -> i32 {
        let mut items = [Item::EMPTY; MAX_ITEMS];
        let (count, incomplete) = match parse_script(text, &mut items) {
            Ok(parsed) => parsed,
            Err(message) => {
                println!("sh: {}", message);
                return 2;
            }
        };
        if incomplete {
            println!("sh: tirnak ya da parantez kapanmadi");
            return 2;
        }
        if open_depth(&items[..count]) != 0 {
            println!("sh: sozdizimi hatasi: if/while/for kapanmadi");
            return 2;
        }
        let status = self.run_items(text, &items[..count], 0, count);
        if let Flow::Exit(code) = self.flow { code } else { status }
    }

    fn run_items(&mut self, text: &[u8], items: &[Item], mut pos: usize, end: usize) -> i32 {
        let mut status = self.status;
        while pos < end && self.flow == Flow::Run {
            let item = items[pos];
            match item.kind {
                ItemKind::Simple => {
                    status = self.run_andor(&text[item.start..item.end]);
                    self.status = status;
                    pos += 1;
                }
                ItemKind::If => {
                    let mut condition = pos;
                    loop {
                        let (Some(then_at), ) = (find(items, condition + 1, end, &[ItemKind::Then]), ) else {
                            return self.syntax_error("then eksik");
                        };
                        let Some(branch) = find(items, then_at + 1, end, &[ItemKind::Elif, ItemKind::Else, ItemKind::Fi]) else {
                            return self.syntax_error("fi eksik");
                        };
                        let condition_status = self.run_condition(text, items, condition, then_at);
                        if self.flow != Flow::Run {
                            pos = end;
                            break;
                        }
                        let fi_at = if items[branch].kind == ItemKind::Fi { Some(branch) } else { find(items, branch + 1, end, &[ItemKind::Fi]) };
                        let Some(fi_at) = fi_at else {
                            return self.syntax_error("fi eksik");
                        };
                        if condition_status == 0 {
                            status = self.run_items(text, items, then_at + 1, branch);
                            pos = fi_at + 1;
                            break;
                        }
                        match items[branch].kind {
                            ItemKind::Elif => condition = branch,
                            ItemKind::Else => {
                                status = self.run_items(text, items, branch + 1, fi_at);
                                pos = fi_at + 1;
                                break;
                            }
                            _ => {
                                status = 0;
                                self.status = 0;
                                pos = fi_at + 1;
                                break;
                            }
                        }
                    }
                }
                ItemKind::While | ItemKind::Until => {
                    let Some(do_at) = find(items, pos + 1, end, &[ItemKind::Do]) else {
                        return self.syntax_error("do eksik");
                    };
                    let Some(done_at) = find(items, do_at + 1, end, &[ItemKind::Done]) else {
                        return self.syntax_error("done eksik");
                    };
                    loop {
                        let condition_status = self.run_condition(text, items, pos, do_at);
                        if self.flow != Flow::Run {
                            break;
                        }
                        let go = if item.kind == ItemKind::While { condition_status == 0 } else { condition_status != 0 };
                        if !go {
                            break;
                        }
                        status = self.run_items(text, items, do_at + 1, done_at);
                        if self.loop_should_stop() {
                            break;
                        }
                    }
                    pos = done_at + 1;
                }
                ItemKind::For => {
                    let Some(do_at) = find(items, pos + 1, end, &[ItemKind::Do]) else {
                        return self.syntax_error("do eksik");
                    };
                    let Some(done_at) = find(items, do_at + 1, end, &[ItemKind::Done]) else {
                        return self.syntax_error("done eksik");
                    };
                    status = self.run_for(text, items, pos, do_at, done_at);
                    pos = done_at + 1;
                }
                _ => return self.syntax_error("beklenmeyen anahtar sozcuk"),
            }
        }
        status
    }

    fn syntax_error(&mut self, message: &str) -> i32 {
        println!("sh: sozdizimi hatasi: {}", message);
        self.status = 2;
        2
    }

    /// Döngü gövdesi bitti: `break`/`continue`/`exit` bayrağına göre döngü durmalı mı?
    fn loop_should_stop(&mut self) -> bool {
        match self.flow {
            Flow::Run => false,
            Flow::Break(levels) => {
                self.flow = if levels > 1 { Flow::Break(levels - 1) } else { Flow::Run };
                true
            }
            Flow::Continue(levels) => {
                if levels > 1 {
                    self.flow = Flow::Continue(levels - 1);
                    true
                } else {
                    self.flow = Flow::Run;
                    false
                }
            }
            Flow::Exit(_) => true,
        }
    }

    /// `if`/`elif`/`while` koşulu: öğenin kendi metni (anahtar sözcükten sonrası) ve ardından `a+1..b` öğeleri.
    fn run_condition(&mut self, text: &[u8], items: &[Item], a: usize, b: usize) -> i32 {
        let mut status = self.status;
        let own = &text[items[a].start..items[a].end];
        if !trim(own).is_empty() {
            status = self.run_andor(own);
            self.status = status;
        }
        if a + 1 < b && self.flow == Flow::Run {
            status = self.run_items(text, items, a + 1, b);
        }
        status
    }

    fn run_for(&mut self, text: &[u8], items: &[Item], at: usize, do_at: usize, done_at: usize) -> i32 {
        let header = &text[items[at].start..items[at].end];
        let mut tokens = [EMPTY_TOKEN; MAX_TOKENS];
        let count = match tokenize(header, &mut tokens) {
            Ok(count) => count,
            Err(message) => return self.syntax_error(message),
        };
        if count == 0 || tokens[0].kind != Kind::Word {
            return self.syntax_error("for: degisken adi eksik");
        }
        let variable = &header[tokens[0].start..tokens[0].end];
        if !is_name_start(variable[0]) || !variable.iter().all(|&byte| is_name_byte(byte)) {
            return self.syntax_error("for: gecersiz degisken adi");
        }
        // sözcük listesini genişlet ve yerel tampona kopyala (gövde çalışırken değişmesin)
        const LIST_BYTES: usize = 4096;
        const LIST_WORDS: usize = 96;
        let mut list = [0u8; LIST_BYTES];
        let mut spans = [(0usize, 0usize); LIST_WORDS];
        let mut words = 0;
        let mut used = 0;
        {
            let mut arena = Arena::new();
            if count >= 2 && &header[tokens[1].start..tokens[1].end] == b"in" {
                for token in &tokens[2..count] {
                    if token.kind != Kind::Word {
                        return self.syntax_error("for: listede islec olamaz");
                    }
                    if let Err(message) = self.expand_word(&header[token.start..token.end], true, true, &mut arena) {
                        println!("sh: {}", message);
                        return 2;
                    }
                }
            } else {
                for position in 0..self.positional_count {
                    let (value, length) = (self.positional[position], self.positional_len[position]);
                    if arena.push(Kind::Word, &value[..length]).is_err() {
                        return self.syntax_error("for: liste cok buyuk");
                    }
                }
            }
            for index in 0..arena.count {
                let word = arena.word(index);
                if words == LIST_WORDS || used + word.len() > LIST_BYTES {
                    return self.syntax_error("for: liste cok buyuk");
                }
                list[used..used + word.len()].copy_from_slice(word);
                spans[words] = (used, used + word.len());
                used += word.len();
                words += 1;
            }
        }
        let mut status = 0;
        for &(start, end) in &spans[..words] {
            if !self.set_var(variable, &list[start..end]) {
                println!("sh: degisken tablosu dolu");
                return 1;
            }
            status = self.run_items(text, items, do_at + 1, done_at);
            if self.loop_should_stop() {
                break;
            }
        }
        status
    }

    /// `&&`, `||` ve `&` ile bağlı boru hatlarını sırayla çalıştırır.
    fn run_andor(&mut self, text: &[u8]) -> i32 {
        let mut pieces = [Piece { start: 0, end: 0, conn: Conn::End }; MAX_PIECES];
        let count = match split_andor(text, &mut pieces) {
            Ok(count) => count,
            Err(message) => {
                println!("sh: {}", message);
                return 2;
            }
        };
        let mut status = self.status;
        let mut skip_next: Option<Conn> = None; // önceki bağlaç
        for index in 0..count {
            let piece = pieces[index];
            let run = match skip_next {
                Some(Conn::And) => status == 0,
                Some(Conn::Or) => status != 0,
                _ => true,
            };
            skip_next = Some(piece.conn);
            if !run {
                continue;
            }
            let body = &text[piece.start..piece.end];
            if trim(body).is_empty() {
                continue;
            }
            status = self.run_pipeline(body, piece.conn == Conn::Background);
            self.status = status;
            if self.flow != Flow::Run {
                break;
            }
        }
        status
    }

    fn run_pipeline(&mut self, text: &[u8], background: bool) -> i32 {
        let mut tokens = [EMPTY_TOKEN; MAX_TOKENS];
        let count = match tokenize(text, &mut tokens) {
            Ok(count) => count,
            Err(message) => {
                println!("sh: {}", message);
                return 2;
            }
        };
        if count == 0 {
            return self.status;
        }
        let mut arena = Arena::new();

        // başındaki NAME=değer atamaları
        let mut first = 0;
        while first < count && tokens[first].kind == Kind::Word && is_assignment(&text[tokens[first].start..tokens[first].end]) {
            let raw = &text[tokens[first].start..tokens[first].end];
            let equals = raw.iter().position(|&byte| byte == b'=').unwrap_or(0);
            arena.reset();
            if let Err(message) = self.expand_word(&raw[equals + 1..], false, false, &mut arena) {
                println!("sh: {}", message);
                return 2;
            }
            let mut value = [0u8; VALUE_MAX];
            let mut length = 0;
            for index in 0..arena.count {
                let word = arena.word(index);
                let take = word.len().min(VALUE_MAX - length);
                value[length..length + take].copy_from_slice(&word[..take]);
                length += take;
            }
            if !self.set_var(&raw[..equals], &value[..length]) {
                println!("sh: degisken tablosu dolu ya da ad cok uzun");
                return 1;
            }
            first += 1;
        }
        if first == count {
            return 0;
        }
        arena.reset();
        for token in &tokens[first..count] {
            let result = match token.kind {
                Kind::Word => self.expand_word(&text[token.start..token.end], true, true, &mut arena),
                kind => arena.push(kind, b""),
            };
            if let Err(message) = result {
                println!("sh: {}", message);
                return 2;
            }
        }

        let mut stages = [Stage::EMPTY; MAX_STAGES];
        let stage_count = match parse(&arena.buf[..arena.len], &arena.tokens[..arena.count], &mut stages) {
            Ok(count) => count,
            Err("") => return 0,
            Err(message) => {
                println!("sh: {}", message);
                return 2;
            }
        };

        if stage_count == 1 && !background {
            if let Some(code) = self.builtin(&stages[0]) {
                return code;
            }
        }

        let (group, pids, launched) = launch(&stages[..stage_count], background, self.interactive);
        if launched == 0 {
            return 1;
        }
        if !background {
            let (stopped, code) = wait_foreground(group, &pids[..launched], &[false; MAX_STAGES][..launched], self.interactive);
            if stopped {
                // Ctrl-Z: iş iş tablosuna "durduruldu" olarak girer
                match add_job(&mut self.jobs, self.next_job, group, pids, launched, text, true, false) {
                    Some(number) => {
                        println!("[{}] Durduruldu   {}", number, core::str::from_utf8(&trim(text)[..trim(text).len().min(JOB_TEXT)]).unwrap_or("?"));
                        self.next_job += 1;
                    }
                    None => {
                        println!("sh: is tablosu dolu; durdurulan is sonlandiriliyor");
                        kill(-(group as i64), 9);
                        kill(-(group as i64), SIGCONT);
                    }
                }
                return 148;
            }
            return code;
        }
        match add_job(&mut self.jobs, self.next_job, group, pids, launched, text, false, true) {
            Some(number) => {
                if self.interactive {
                    println!("[{}] {}", number, pids[0]);
                }
                self.next_job += 1;
            }
            None => {
                println!("sh: cok fazla arka plan isi; bu is ikinci plana alinamadi, bekleniyor");
                wait_foreground(group, &pids[..launched], &[false; MAX_STAGES][..launched], self.interactive);
            }
        }
        0
    }

    /// Yerleşik komut ise çalıştırır ve çıkış durumunu döndürür; değilse `None`.
    fn builtin(&mut self, stage: &Stage) -> Option<i32> {
        let argv = &stage.argv[..stage.argc];
        let name = argv[0];
        let code = match name {
            ":" | "true" => 0,
            "false" => 1,
            "exit" => {
                // Argümansız `exit`: betikte son komutun durumu (POSIX), etkileşimli kabukta 0
                let code = if argv.len() > 1 { parse_number(argv[1]) } else if self.interactive { 0 } else { self.status };
                self.flow = Flow::Exit(code);
                code
            }
            "break" | "continue" => {
                let levels = if argv.len() > 1 { parse_number(argv[1]).max(1) as u32 } else { 1 };
                self.flow = if name == "break" { Flow::Break(levels) } else { Flow::Continue(levels) };
                0
            }
            "cd" => {
                let target = if argv.len() > 1 { argv[1] } else { "/" };
                let result = chdir(target);
                if result < 0 {
                    println!("sh: cd: {}: dizine gecilemedi ({})", target, result);
                    1
                } else {
                    0
                }
            }
            "jobs" => {
                for job in self.jobs.iter().filter(|job| job.active) {
                    let state = if job.stopped { "Durduruldu" } else { "Calisiyor" };
                    println!("[{}] {} {}   {}", job.number, job.group, state, job.text());
                }
                0
            }
            "fg" => foreground_job(&mut self.jobs, argv.get(1).map(|text| parse_number(text) as u32)),
            "bg" => background_job(&mut self.jobs, argv.get(1).map(|text| parse_number(text) as u32)),
            "test" | "[" => {
                let mut args = &argv[1..];
                if name == "[" {
                    if args.last() != Some(&"]") {
                        println!("sh: [: ] eksik");
                        return Some(2);
                    }
                    args = &args[..args.len() - 1];
                }
                match eval_test(args) {
                    Ok(true) => 0,
                    Ok(false) => 1,
                    Err(message) => {
                        println!("sh: {}", message);
                        2
                    }
                }
            }
            "export" | "unset" | "shift" | "read" => self.variable_builtin(name, &argv[1..]),
            "help" => {
                println!("yerlesik: cd [dizin], exit [kod], jobs, fg [numara], bg [numara], test/[ ], export, unset, shift, read, break, continue, true, false, :");
                println!("programlar /bin altinda: ls cat echo mkdir rm pwd wc grep sleep kill (ve test programlari)");
                println!("boru: a | b   yonlendirme: < > >>   a && b   a || b   a ; b   arka plan: komut &   Ctrl-Z: durdur (bg/fg ile devam)");
                println!("degiskenler: NAME=deger  $NAME  $?  $1  $(komut)   if/while/for ... done   sh dosya   sh -c 'komut'");
                0
            }
            _ => return None,
        };
        Some(code)
    }

    fn variable_builtin(&mut self, name: &str, args: &[&str]) -> i32 {
        match name {
            "export" => {
                for arg in args {
                    if let Some(equals) = arg.find('=') {
                        if !self.set_var(&arg.as_bytes()[..equals], &arg.as_bytes()[equals + 1..]) {
                            println!("sh: export: degisken tablosu dolu");
                            return 1;
                        }
                    }
                }
                0
            }
            "unset" => {
                for arg in args {
                    self.unset_var(arg.as_bytes());
                }
                0
            }
            "shift" => {
                let count = args.first().map_or(1, |text| parse_number(text).max(0) as usize);
                if count > self.positional_count {
                    return 1;
                }
                for index in 0..self.positional_count - count {
                    self.positional[index] = self.positional[index + count];
                    self.positional_len[index] = self.positional_len[index + count];
                }
                self.positional_count -= count;
                0
            }
            _ => {
                // read NAME: stdin'den bir satır
                let Some(variable) = args.first() else {
                    println!("sh: read: degisken adi eksik");
                    return 2;
                };
                let mut line = [0u8; VALUE_MAX];
                let mut length = 0;
                let mut got_any = false;
                loop {
                    let mut byte = [0u8; 1];
                    if read(0, &mut byte) <= 0 {
                        break;
                    }
                    got_any = true;
                    if byte[0] == b'\n' {
                        break;
                    }
                    if length < VALUE_MAX {
                        line[length] = byte[0];
                        length += 1;
                    }
                }
                self.set_var(variable.as_bytes(), &line[..length]);
                if got_any { 0 } else { 1 }
            }
        }
    }
}

/// Etkileşimli döngü: satırları biriktirir; tırnak ya da `if`/`for`/`while` açıksa devam istemi (`> `) verir.
fn interactive(shell: &mut Shell) -> i32 {
    println!("RustOS kabugu. Komutlar icin: help");
    let buffer = LINE.get();
    let mut used = 0;
    loop {
        reap_jobs(&mut shell.jobs);
        if used == 0 {
            print_prompt();
        } else {
            print!("> ");
        }
        let count = read(0, &mut buffer[used..]);
        if count <= 0 {
            println!();
            return 0;
        }
        used += count as usize;
        let text = &buffer[..used];
        let mut items = [Item::EMPTY; MAX_ITEMS];
        match parse_script(text, &mut items) {
            Err(message) => {
                println!("sh: {}", message);
                used = 0;
                continue;
            }
            Ok((item_count, incomplete)) => {
                let depth = open_depth(&items[..item_count]);
                if (incomplete || depth > 0) && used < buffer.len() - 256 {
                    continue; // komut tamamlanmadı: devam satırı oku
                }
                let status = if incomplete || depth > 0 {
                    println!("sh: komut tamamlanamadi; satir birakildi");
                    2
                } else {
                    shell.run_items(text, &items[..item_count], 0, item_count)
                };
                shell.status = status;
                used = 0;
            }
        }
        if let Flow::Exit(code) = shell.flow {
            return code;
        }
        shell.flow = Flow::Run;
    }
}

fn main(args: &[&str]) -> i32 {
    // sh -c 'komut' [ad [argümanlar]]
    if args.len() >= 3 && args[1] == "-c" {
        let mut shell = Shell::new(false);
        shell.set_script(args.get(3).copied().unwrap_or("sh"), args.get(4..).unwrap_or(&[]));
        return shell.run_text(args[2].as_bytes());
    }
    // sh dosya [argümanlar]
    if args.len() >= 2 {
        let fd = open(args[1], O_RDONLY);
        if fd < 0 {
            println!("sh: {}: acilamadi ({})", args[1], fd);
            return 127;
        }
        let buffer = SCRIPT.get();
        let (length, complete) = match read_to_end(fd as u64, buffer) {
            Ok(result) => result,
            Err(error) => {
                println!("sh: {}: okunamadi ({})", args[1], error);
                return 1;
            }
        };
        close(fd as u64);
        if !complete {
            println!("sh: {}: betik cok buyuk (en fazla {} bayt)", args[1], SCRIPT_BYTES);
            return 1;
        }
        let mut shell = Shell::new(false);
        shell.set_script(args[1], &args[2..]);
        return shell.run_text(&buffer[..length]);
    }
    let mut shell = Shell::new(true);
    interactive(&mut shell)
}

entry!(main);
