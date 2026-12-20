use multiplexer_text::glob::{
    self, CharacterInfo, FOLD_VISITED_MAX, FoldScratch, MATCH_STEPS_MAX, MatchError, PrimClass,
    WorkBudget,
};
use multiplexer_text::{vis, width};

#[test]
fn glob_matches_lean_examples_and_quirks() {
    let cases: &[(&[u8], &[u8], bool)] = &[
        (b"", b"", true),
        (b"", b"a", false),
        (b"a", b"", false),
        (b"abc", b"abc", true),
        (b"abc", b"ab", false),
        (b"ab", b"abc", false),
        (b"a", b"A", false),
        (b"a b", b"a b", true),
        (b"a:b.c", b"a:b.c", true),
        (b"$0", b"$0", true),
        ("é".as_bytes(), "é".as_bytes(), true),
        ("é".as_bytes(), b"e", false),
        (b"*", b".a", true),
        (b"?", b".", true),
        (b"?a", b".a", true),
        (b"[!a]*", b".a", true),
        (b"*", b"a/b", true),
        (b"*", b"/", true),
        (b"a?b", b"a/b", true),
        (b"a[!x]b", b"a/b", true),
        (b"a[/]b", b"a/b", true),
        (b"a/*", b"a/.b", true),
        (b"a/?", b"a/.", true),
        (b"foo*", b"foo/bar", true),
        (b"*", b"", true),
        (b"**", b"", true),
        (b"*", b"abc", true),
        (b"?", b"", false),
        (b"?", b"a", true),
        (b"?", b"ab", false),
        (b"*?", b"", false),
        (b"*?", b"a", true),
        (b"?*", b"a", true),
        (b"*?*?*", b"a", false),
        (b"*?*?*", b"ab", true),
        (b"*?*?*", b"abc", true),
        (b"*a", b"ba", true),
        (b"*a", b"baa", true),
        (b"*a", b"bab", false),
        (b"a*b*c", b"axbxbxc", true),
        (b"*ab*ab", b"abab", true),
        (b"*ab*ab", b"aba", false),
        (b"a*", b"a", true),
        (b"*([a])", b"(a)", true),
        (b"\\", b"", false),
        (b"\\", b"\\", false),
        (b"a\\", b"a", false),
        (b"a\\", b"a\\", false),
        (b"*\\", b"a", false),
        (b"*\\", b"a\\", false),
        (b"\\\\", b"\\", true),
        (b"\\*", b"*", true),
        (b"\\*", b"a", false),
        (b"\\?", b"?", true),
        (b"\\?", b"a", false),
        (b"\\[a]", b"[a]", true),
        (b"\\[a]", b"a", false),
        (b"\\a", b"a", true),
        (b"\\\xc3\xa9", b"\xc3\xa9", true),
        (b"\\\xff", b"\xff", true),
        (b"[abc]", b"b", true),
        (b"[abc]", b"d", false),
        (b"[abc]", b"", false),
        (b"[!abc]", b"d", true),
        (b"[!abc]", b"a", false),
        (b"[!abc]", b"", false),
        (b"[^abc]", b"d", true),
        (b"[^abc]", b"a", false),
        (b"[^abc]", b"^", true),
        (b"[a^]", b"^", true),
        (b"[a!]", b"!", true),
        (b"[!!]", b"!", false),
        (b"[!!]", b"a", true),
        (b"[]a]", b"]", true),
        (b"[]a]", b"a", true),
        (b"[!]a]", b"]", false),
        (b"[!]a]", b"b", true),
        (b"[^]a]", b"]", false),
        (b"[]-a]", b"_", true),
        (b"[-a]", b"-", true),
        (b"[-a]", b"a", true),
        (b"[a-]", b"a", true),
        (b"[a-]", b"-", true),
        (b"[!-a]", b"-", false),
        (b"[--0]", b".", true),
        (b"[+--]", b",", true),
        (b"[a-c-e]", b"b", true),
        (b"[a-c-e]", b"d", false),
        (b"[a-c-e]", b"-", true),
        (b"[a-z]", b"B", false),
        (b"[A-z]", b"_", true),
        (b"[z-a]", b"m", false),
        (b"[\\]]", b"]", true),
        (b"[\\-]", b"-", true),
        (b"[\\\\]", b"\\", true),
        (b"[\\!a]", b"!", true),
        (b"[\\!a]", b"b", false),
        (b"[\\^a]", b"^", true),
        (b"[a\\-z]", b"m", false),
        (b"[a\\-z]", b"-", true),
        (b"[\\a-c]", b"b", true),
        (b"[A-\\\\]", b"\\", true),
        (b"[A-\\]]", b"B", true),
        (b"[A-\\]]", b"]", true),
        (b"[A-\\]", b"B", false),
        (b"[A-\\]", b"[A-]", true),
        (b"[a-\\-]", b"a", false),
        (b"[a-\\-]", b"-", false),
        (b"[a\\]", b"a", false),
        (b"[a\\]", b"[a]", true),
        (b"[\\", b"[\\", false),
        (b"[a-\\", b"[a-\\", false),
        (b"[", b"[", true),
        (b"[a", b"[a", true),
        (b"[a", b"a", false),
        (b"[a*", b"[aXYZ", true),
        (b"[]", b"[]", true),
        (b"[]", b"]", false),
        (b"[!]", b"[!]", true),
        (b"[^]", b"[^]", true),
        (b"[!a", b"[!a", true),
        (b"[!a", b"b", false),
        (b"[![", b"[![", true),
        (b"[!a-c", b"[!a-c", true),
        (b"[a-", b"[a-", false),
        (b"[a\\", b"[a\\", false),
        (b"[!a-\\", b"[!a-\\", false),
        (b"*[a", b"xx[a", true),
        (b"*[a*b", b"x[aZZb", true),
        (b"[[:alpha:]", b"[[:alpha:]", false),
        (b"[[:alnum:]]", b"7", true),
        (b"[[:alnum:]]", b"_", false),
        (b"[[:alpha:]]", b"Z", true),
        (b"[[:alpha:]]", b"5", false),
        (b"[[:blank:]]", b"\t", true),
        (b"[[:blank:]]", b" ", true),
        (b"[[:blank:]]", b"\xe3\x80\x80", true),
        (b"[[:blank:]]", b"\xc2\xa0", false),
        (b"[[:cntrl:]]", b"\x01", true),
        (b"[[:cntrl:]]", b"\x7f", true),
        (b"[[:cntrl:]]", b"\xc2\x80", true),
        (b"[[:cntrl:]]", b"\xe2\x80\xa8", true),
        (b"[[:digit:]]", b"9", true),
        (b"[[:digit:]]", b"\xd9\xa0", false),
        (b"[[:graph:]]", b"!", true),
        (b"[[:graph:]]", b" ", false),
        (b"[[:lower:]]", b"z", true),
        (b"[[:print:]]", b" ", true),
        (b"[[:print:]]", b"\t", false),
        (b"[[:print:]]", b"\xe3\x80\x80", true),
        (b"[[:punct:]]", b"!", true),
        (b"[[:space:]]", b"\n", true),
        (b"[[:space:]]", b"\xe2\x80\xa8", true),
        (b"[[:space:]]", b"\xc2\xa0", false),
        (b"[[:xdigit:]]", b"f", true),
        (b"[[:xdigit:]]", b"\xef\xbc\xa1", false),
        (b"[[:combining:]]", b"a", false),
        (b"[[:combining_level3:]]", b"\xcc\x81", false),
        (b"[[:combining_level3:]]", b":]", true),
        (b"[[:foo:]]", b"a", false),
        (b"[[:foo:]a]", b"a", false),
        (b"[a[:foo:]]", b"a", true),
        (b"[[::]]", b"a", false),
        (b"[a[::]]", b"a", true),
        (b"[[:z:]]", b"z]", true),
        (b"[a[:z:]]", b"a]", true),
        (b"[a[:A:]]", b"a]", true),
        (b"[[:alpha:]-z]", b"-", true),
        (b"[A-[:alpha:]]", b"B]", true),
        (b"[[=a=]]", b"a", true),
        (b"[[=a=]]", b"\xc3\xa1", false),
        (b"[[=a=]]", b"A", false),
        (b"[[=\xc3\xa9=]]", b"\xc3\xa9", true),
        (b"[[=\\=]]", b"\\", true),
        (b"[[=]=]]", b"]", true),
        (b"[[===]]", b"=", true),
        (b"[[==]]", b"[]", true),
        (b"[[==]]", b"=]", true),
        (b"[[=xy=]a]", b"[a]", true),
        (b"[a[==]]", b"a", false),
        (b"[a[=xy=]]", b"a", false),
        (b"[a[=a]", b"a", false),
        (b"[[=a=]-c]", b"b", false),
        (b"[[=a=]-c]", b"-", true),
        (b"[a-[=c=]]", b"=]", true),
        (b"[A-[=c=]]", b"B]", true),
        (b"[![=a=]]", b"b", true),
        (b"[[.a.]]", b"a", true),
        (b"[[.a.]]", b"b", false),
        (b"[[.\xc3\xa9.]]", b"\xc3\xa9", true),
        (b"[[...]]", b".", true),
        (b"[[.].]]", b"]", true),
        (b"[[.\\.]]", b"\\", true),
        (b"[[.a.]-c]", b"b", true),
        (b"[a-[.c.]]", b"b", true),
        (b"[[.a.]-[.c.]]", b"b", true),
        (b"[[.a.]-]", b"a", false),
        (b"[[.a.]-]", b"-", true),
        (b"[[.ab.]]", b"ab", false),
        (b"[[.ab.]a]", b"a", false),
        (b"[[..]]", b".", false),
        (b"[a[.ab.]]", b"a", true),
        (b"[a[..]]", b"a", true),
        (b"[[.a", b"[[.a", false),
        (b"[a[.b", b"a", false),
        (b"[\xc3\xa0-\xc3\xbf]", b"\xc3\xa9", true),
        (b"[\x01-\xc3\xbf]", b"\xc3\xbf", true),
        (b"[\x01-\xc3\xbf]", b"\xc4\x80", false),
        (b"[\xce\xb1-\xcf\x89]", b"\xce\xb2", false),
        (b"[\xce\xb1-\xcf\x89]", b"\xce\xb1", false),
        (b"[\xce\xb1-\xce\xb1]", b"\xce\xb1", false),
        (b"[\xc3\xa9-\xce\xb1]", b"\xc3\xa9", true),
        (b"[\xc3\xa9-\xce\xb1]", b"\xc3\xaa", false),
        (b"[\xc3\xa9-\xce\xb1]", b"\xce\xb1", false),
        (b"[\xc3\xbf-\xc4\x80]", b"\xc3\xbf", true),
        (b"[\xc3\xbf-\xc4\x80]", b"\xc4\x80", false),
        (b"[a-\xce\xb1]", b"a", true),
        (b"[a-\xce\xb1]", b"b", true),
        (b"[a-\xce\xb1]", b"\xc3\xa9", false),
        (b"[\xc4\x80-z]", b"a", false),
        (b"[\xc4\x80-z]", b"\xc4\x80", false),
        (b"[\xce\xb1-a]", b"a", false),
        (b"[!a-\\]", b"\xce\xb2", true),
        (b"[!a-\\]", b"x", false),
        (b"[!a-\\]]", b"\xce\xb2", false),
        (b"[!a-\\]]", b"\xce\xb2]", true),
        (b"[!a-[.c.]]", b"\xce\xb2", false),
        (b"[!a-[.c.]]", b"\xce\xb2]", true),
        (b"[!a-[.ab.]]", b"\xce\xb2]", true),
        (b"[!a-[.ab.]]", b"x", false),
        (b"[!a-\\]\xce\xb2]", b"\xce\xb2\xce\xb2]", true),
        (b"?", b"\xc3\xa9", true),
        (b"??", b"\xc3\xa9", true),
        (b"???", b"\xc3\xa9", false),
        (b"?", b"\xe2\x82\xac", true),
        (b"??", b"\xe2\x82\xac", false),
        (b"???", b"\xe2\x82\xac", true),
        (b"?", b"\xf0\x9f\x98\x80", true),
        (b"????", b"\xf0\x9f\x98\x80", true),
        (b"[\xc3\xa9]?", b"\xc3\xa9", true),
        (b"[!a][!a]", b"\xc3\xa9", true),
        (b"[!\xc3\xa9]", b"\xc3\xa9", false),
        (b"[!\xce\xb2][!\xce\xb2]", b"\xc3\xa9", true),
        (b"[!\xce\xb1][!\xce\xb1]", b"\xce\xb2", false),
        (b"[\xce\xb1-\xcf\x89]?", b"\xce\xb2", true),
        (b"[[:alpha:]][[:alpha:]]", b"\xc3\xa9", false),
        (b"?", b"\xff", true),
        (b"?", b"\xc3", true),
        (b"??", b"\xc0\xaf", true),
        (b"?", b"\xc0\xaf", false),
        (b"?", b"\xed\xa0\x80", false),
        (b"???", b"\xed\xa0\x80", true),
        (b"?", b"\xf4\x90\x80\x80", true),
        (b"????", b"\xf4\x90\x80\x80", true),
        (b"?", b"\xf8\x88\x80\x80\x80", true),
        (b"?", b"\xf8\x87\xbf\xbf\xbf", false),
        (b"?", b"\xfc\x84\x80\x80\x80\x80", true),
        (b"?", b"\xfd\xbf\xbf\xbf\xbf\xbf", true),
        (b"[\xc0-\xff][\x80-\xbf]", b"\xc3\xa9", true),
        (b"[[:alpha:]]*", b"\xc3\xa9\xff", false),
        (b"[[:alpha:]]*", b"a\xff", true),
        (b"*\xff", b"\xc3\xa9\xff", true),
        (b"\xff[[:alpha:]]", b"\xff\xc3\xa9", false),
        (b"\xff[![:combining:]]", b"\xffa", true),
        (b"\xff[[:combining:]]", b"\xff\x80", false),
        (b"[\x80-\xff]", b"\xff", true),
        (b"\\\xc3\xa9\xff", b"\xc3\xa9\xff", true),
    ];

    for &(pattern, name, expected) in cases {
        assert_eq!(
            glob::matches(pattern, name),
            Ok(expected),
            "pattern={pattern:02x?} name={name:02x?}"
        );
    }

    let mut max_skip_ok = Vec::with_capacity(2053);
    max_skip_ok.extend_from_slice(b"[a[:");
    max_skip_ok.resize(max_skip_ok.len() + 2046, b'a');
    max_skip_ok.extend_from_slice(b":]]");
    assert_eq!(glob::matches(&max_skip_ok, b"a"), Ok(true));

    let mut max_skip_fail = Vec::with_capacity(2054);
    max_skip_fail.extend_from_slice(b"[a[:");
    max_skip_fail.resize(max_skip_fail.len() + 2047, b'a');
    max_skip_fail.extend_from_slice(b":]]");
    assert_eq!(glob::matches(&max_skip_fail, b"a"), Ok(false));

    let many_stars = b"*a*a*a*a*a*a*a*a*a*a*a*a*a*a*a*a*a*a*a*a*b";
    let many_as = [b'a'; 64];
    assert_eq!(glob::matches(many_stars, &many_as), Ok(false));
    assert_eq!(glob::matches_fold(many_stars, &many_as), Ok(false));
}

#[test]
fn glob_matches_with_and_fold() {
    let non_ascii = |class: PrimClass, point: u32| {
        matches!(
            (class, point),
            (PrimClass::Alpha | PrimClass::Lower, 0x00e9) | (PrimClass::Combining, 0x0301)
        )
    };
    assert_eq!(
        glob::matches_with(b"[[:alpha:]]", "é".as_bytes(), non_ascii),
        Ok(true)
    );
    assert_eq!(
        glob::matches_with(b"[[:lower:]]", "é".as_bytes(), non_ascii),
        Ok(true)
    );
    assert_eq!(
        glob::matches_with(b"[[:upper:]]", "é".as_bytes(), non_ascii),
        Ok(false)
    );
    assert_eq!(
        glob::matches_with(b"[[:combining:]]", "\u{0301}".as_bytes(), non_ascii),
        Ok(true)
    );

    assert_eq!(glob::matches_fold(b"[[:upper:]]", b"A"), Ok(true));
    assert_eq!(glob::matches_fold(b"[[:upper:]]", b"a"), Ok(false));
    assert_eq!(glob::matches_fold(b"Foo*BAR", b"fOOxyzbar"), Ok(true));
    assert_eq!(glob::matches_fold(b"[A-Z]", b"m"), Ok(true));
    assert_eq!(glob::matches_fold(b"[a-z]", b"M"), Ok(true));
    assert_eq!(glob::matches_fold(b"[[.A.]]", b"a"), Ok(false));
    assert_eq!(glob::matches_fold(b"[[.A.]]", b"A"), Ok(true));
    assert_eq!(glob::matches_fold(b"[[=A=]]", b"a"), Ok(false));
    assert_eq!(glob::matches_fold(b"[[.a.]-]", b"-"), Ok(true));
    assert_eq!(glob::matches_fold(b"[[.a.]-]", b"a"), Ok(false));
    assert_eq!(glob::matches_fold(b"*[aa-[:b]*:]]Z", b"baZ"), Ok(true));
    assert_eq!(glob::matches(b"*[aa-[:b]*:]]Z", b"baZ"), Ok(false));
    assert_eq!(
        glob::matches_fold(b"*[aa-[:b]*:]]Z*[c]W*", b"baZcW:]]Zxx"),
        Ok(true)
    );
    assert_eq!(
        glob::matches_fold(
            b"*[a]*[a]*[a]*[a]*[a]*[a]*[a]*[a]*[a]*[a]*[a]*[a]*[a]*[a]*[a]*[a]*[a]*[a]*[a]*[a]*b",
            &[b'a'; 64]
        ),
        Ok(false)
    );

    let table = |point: u32| match point {
        0x00c9 => Some(CharacterInfo {
            lower: 0x00e9,
            upper: 0x00c9,
            classes: CharacterInfo::ALNUM
                | CharacterInfo::ALPHA
                | CharacterInfo::GRAPH
                | CharacterInfo::PRINT
                | CharacterInfo::UPPER,
        }),
        0x00e9 => Some(CharacterInfo {
            lower: 0x00e9,
            upper: 0x00c9,
            classes: CharacterInfo::ALNUM
                | CharacterInfo::ALPHA
                | CharacterInfo::GRAPH
                | CharacterInfo::PRINT
                | CharacterInfo::LOWER,
        }),
        _ => None,
    };
    assert_eq!(
        glob::matches_fold_with("É".as_bytes(), "é".as_bytes(), table),
        Ok(true)
    );
    assert_eq!(
        glob::matches_fold_with(b"[[:upper:]]", "É".as_bytes(), table),
        Ok(true)
    );
    assert_eq!(
        glob::matches_fold_with(b"[[:upper:]]", "é".as_bytes(), table),
        Ok(false)
    );
}

#[test]
fn glob_work_limit() {
    let make_brackets = |count: usize| {
        let mut pattern = Vec::with_capacity(count + 1);
        pattern.push(b'*');
        pattern.resize(count + 1, b'[');
        let mut name = Vec::with_capacity(count + 1);
        name.resize(count, b'[');
        name.push(b'x');
        (pattern, name)
    };
    let (pattern_under, name_under) = make_brackets(113);
    assert_eq!(glob::matches(&pattern_under, &name_under), Ok(false));
    let (pattern_over, name_over) = make_brackets(114);
    assert_eq!(
        glob::matches(&pattern_over, &name_over),
        Err(MatchError::StepLimit {
            max: MATCH_STEPS_MAX,
        })
    );

    let make_unterminated_classes = |count: usize| {
        let mut pattern = Vec::with_capacity(2 * count + 1);
        pattern.push(b'[');
        for _ in 0..count {
            pattern.extend_from_slice(b"[:");
        }
        pattern
    };
    let fold_under = make_unterminated_classes(706);
    assert_eq!(glob::matches_fold(&fold_under, b"a"), Ok(false));
    let fold_over = make_unterminated_classes(707);
    let err = glob::matches_fold(&fold_over, b"a").unwrap_err();
    assert_eq!(
        err,
        MatchError::StepLimit {
            max: MATCH_STEPS_MAX,
        }
    );
    assert_eq!(err.to_string(), "glob match exceeded 1000000 steps");
}

#[test]
fn glob_shared_budget_exhausts_on_second_match() {
    let mut first_plain = WorkBudget::new(15);
    assert_eq!(
        glob::matches_budget(b"abc", b"abc", &mut first_plain),
        Ok(true)
    );
    assert_eq!(first_plain.limit(), 15);
    assert_eq!(first_plain.remaining(), 5);

    let mut second_plain = WorkBudget::new(15);
    assert_eq!(
        glob::matches_budget(b"abc", b"abc", &mut second_plain),
        Ok(true)
    );
    assert_eq!(second_plain.remaining(), 5);

    let mut shared_plain = WorkBudget::new(15);
    assert_eq!(
        glob::matches_budget(b"abc", b"abc", &mut shared_plain),
        Ok(true)
    );
    assert_eq!(shared_plain.remaining(), 5);
    assert_eq!(
        glob::matches_budget(b"abc", b"abc", &mut shared_plain),
        Err(MatchError::StepLimit { max: 15 })
    );
    assert_eq!(shared_plain.remaining(), 0);

    let mut scratch = FoldScratch::new();
    let mut first_fold = WorkBudget::new(15);
    assert_eq!(
        glob::matches_fold_budget(b"ABC", b"abc", &mut first_fold, &mut scratch),
        Ok(true)
    );
    assert_eq!(first_fold.remaining(), 5);

    let mut second_fold = WorkBudget::new(15);
    assert_eq!(
        glob::matches_fold_budget(b"ABC", b"abc", &mut second_fold, &mut scratch),
        Ok(true)
    );
    assert_eq!(second_fold.remaining(), 5);

    let mut shared_fold = WorkBudget::new(15);
    assert_eq!(
        glob::matches_fold_budget(b"ABC", b"abc", &mut shared_fold, &mut scratch),
        Ok(true)
    );
    assert_eq!(shared_fold.remaining(), 5);
    assert_eq!(
        glob::matches_fold_budget(b"ABC", b"abc", &mut shared_fold, &mut scratch),
        Err(MatchError::StepLimit { max: 15 })
    );
    assert_eq!(shared_fold.remaining(), 0);

    let mut zero = WorkBudget::new(0);
    assert_eq!(
        glob::matches_budget(b"", b"", &mut zero),
        Err(MatchError::StepLimit { max: 0 })
    );

    let over_stars = (FOLD_VISITED_MAX as usize) + 1;
    let mut pattern = Vec::with_capacity(1 + over_stars * 2 + 3);
    pattern.push(0xff);
    for _ in 0..over_stars {
        pattern.extend_from_slice(b"*a");
    }
    pattern.extend_from_slice(b"[b]");
    let mut name = Vec::with_capacity(1 + over_stars + 1);
    name.push(0xff);
    name.resize(1 + over_stars, b'a');
    name.push(b'c');
    let mut cap_budget = WorkBudget::new(MATCH_STEPS_MAX);
    assert_eq!(
        glob::matches_fold_budget(&pattern, &name, &mut cap_budget, &mut scratch),
        Err(MatchError::StepLimit {
            max: MATCH_STEPS_MAX,
        })
    );
}

#[test]
fn glob_budget_variants_match_existing_across_syntax_classes() {
    let non_ascii = |class: PrimClass, point: u32| {
        matches!(
            (class, point),
            (PrimClass::Alpha | PrimClass::Lower, 0x00e9)
        )
    };
    let table = |point: u32| match point {
        0x00c9 => Some(CharacterInfo {
            lower: 0x00e9,
            upper: 0x00c9,
            classes: CharacterInfo::ALNUM
                | CharacterInfo::ALPHA
                | CharacterInfo::GRAPH
                | CharacterInfo::PRINT
                | CharacterInfo::UPPER,
        }),
        0x00e9 => Some(CharacterInfo {
            lower: 0x00e9,
            upper: 0x00c9,
            classes: CharacterInfo::ALNUM
                | CharacterInfo::ALPHA
                | CharacterInfo::GRAPH
                | CharacterInfo::PRINT
                | CharacterInfo::LOWER,
        }),
        _ => None,
    };

    let cases: &[(&[u8], &[u8], bool, bool, bool, bool)] = &[
        (b"session-0", b"session-0", true, true, true, true),
        (b"foo*?bar*", b"fooXYZbar", true, true, true, true),
        (b"a\\*b\\[c\\]\\\\", b"a*b[c]\\", true, true, true, true),
        (b"[a-z][0-9]", b"M7", false, false, true, true),
        (b"[!]a][^0-9]", b"bx", true, true, true, true),
        (
            b"[[:alpha:]][[:digit:]]",
            "é5".as_bytes(),
            false,
            true,
            false,
            true,
        ),
        (b"[[=A=]]*", b"Abc", true, true, true, true),
        (b"[[.a.]-c]x", b"bx", true, true, true, true),
        (b"*[aa-[:b]*:]]Z", b"baZ", false, false, true, true),
        (b"[\x80-\xff]*\xff", b"\xfeab\xff", true, true, true, true),
    ];

    let mut scratch = FoldScratch::new();
    for &(pattern, name, want_plain, want_with, want_fold, want_fold_with) in cases {
        let mut budget = WorkBudget::new(MATCH_STEPS_MAX);
        assert_eq!(glob::matches(pattern, name), Ok(want_plain));
        assert_eq!(
            glob::matches_budget(pattern, name, &mut budget),
            Ok(want_plain)
        );

        let mut budget = WorkBudget::new(MATCH_STEPS_MAX);
        assert_eq!(glob::matches_with(pattern, name, non_ascii), Ok(want_with));
        assert_eq!(
            glob::matches_budget_with(pattern, name, &mut budget, non_ascii),
            Ok(want_with)
        );

        let mut budget = WorkBudget::new(MATCH_STEPS_MAX);
        assert_eq!(glob::matches_fold(pattern, name), Ok(want_fold));
        assert_eq!(
            glob::matches_fold_budget(pattern, name, &mut budget, &mut scratch),
            Ok(want_fold)
        );

        let mut budget = WorkBudget::new(MATCH_STEPS_MAX);
        assert_eq!(
            glob::matches_fold_with(pattern, name, table),
            Ok(want_fold_with)
        );
        assert_eq!(
            glob::matches_fold_budget_with(pattern, name, &mut budget, &mut scratch, table),
            Ok(want_fold_with)
        );
    }
}

#[test]
fn width_lookup_and_bytes() {
    let code_points: &[(u32, u32)] = &[
        (0x0000, 1),
        (0x0020, 1),
        (0x0041, 1),
        (0x007f, 1),
        (0x0080, 0),
        (0x009f, 0),
        (0x00a0, 1),
        (0x00e9, 1),
        (0x0300, 0),
        (0x036f, 0),
        (0x0370, 1),
        (0x1100, 2),
        (0x115f, 2),
        (0x1160, 0),
        (0x11ff, 0),
        (0x261d, 2),
        (0x754c, 2),
        (0x1_f1e6, 1),
        (0x1_f1ff, 1),
        (0x1_f600, 2),
        (0x1_faf8, 2),
        (0xe_0100, 0),
        (0xe_01ef, 0),
        (0xe_01f0, 1),
        (0x13_ffff, 1),
    ];
    for &(point, expected) in code_points {
        assert_eq!(width::code_point(point), expected, "point={point:#x}");
    }

    let strings: &[(&[u8], u32)] = &[
        (b"", 0),
        (&[1, 127], 0),
        (&[194, 169], 1),
        (&[0xc2, 0x41], 1),
        (&[194], 0),
        (&[169], 0),
        ("é界".as_bytes(), 3),
        ("A界éZ".as_bytes(), 5),
        ("e\u{0301}".as_bytes(), 1),
        ("\u{0080}\u{009f}".as_bytes(), 0),
        (b"\xc0\xaf", 0),
        (b"\xed\xa0\x80", 0),
        (b"\xf4\x90\x80\x80", 1),
        (b"\xf5\x80\x80\x80", 0),
    ];
    for &(input, expected) in strings {
        assert_eq!(width::bytes(input), expected, "input={input:02x?}");
    }
}

#[test]
fn vis_escape_lean_examples() {
    let cases: &[(&[u8], &[u8])] = &[
        (b"", b"''"),
        (b"split-window", b"split-window"),
        (b"a*b", b"a*b"),
        ("café".as_bytes(), "café".as_bytes()),
        (&[0xe7, 0x95, 0x8c], &[0xe7, 0x95, 0x8c]),
        (&[0xf0, 0x9f, 0x98, 0x80], &[0xf0, 0x9f, 0x98, 0x80]),
        (b"x~y", b"x~y"),
        (b"~", b"\\~"),
        (b"~foo", b"\\~foo"),
        (b"~ a", b"\"\\~ a\""),
        (b"~\"", b"'~\"'"),
        (b" ", b"\" \""),
        (b"#", b"\\#"),
        (b";", b"\\;"),
        (b"'", b"\\'"),
        (b"$", b"\\$"),
        (b"{", b"\\{"),
        (b"}", b"\\}"),
        (b"%", b"\\%"),
        (b"\"", b"\\\""),
        (b"\\", b"\\\\"),
        (b"a\"b", b"'a\"b'"),
        (b"a\"\\b", b"'a\"\\\\b'"),
        (b"a b", b"\"a b\""),
        (b"a \"b\"", b"\"a \\\"b\\\"\""),
        (b"$HOME", b"\"\\$HOME\""),
        (b"$_x", b"\"\\$_x\""),
        (b"${x}", b"\"\\${x}\""),
        (b"$1", b"\"$1\""),
        (b"a $", b"\"a $\""),
        (b"left\tright", b"left\\tright"),
        (b"\x07\x08\t\n\x0b\x0c\r", b"\\a\\b\\t\\n\\v\\f\\r"),
        (&[126, 92, 10, 27, 255], b"\\~\\\\\\n\\033\\377"),
        (b"a\x00b", b"a\\000b"),
        (b"\xf4\x90\x80\x80", b"\xf4\x90\x80\x80"),
        (b"\xc0\xaf", b"\\300\\257"),
        (b"\xed\xa0\x80", b"\\355\\240\\200"),
        (b"\xf5\x80\x80\x80", b"\\365\\200\\200\\200"),
        (&[0xc2, 0x41], b"\\302A"),
        (&[0xe2, 0x82], b"\\342\\202"),
        (&[0xf0, 0x9f, 0x98], b"\\360\\237\\230"),
    ];

    let mut buffer = Vec::new();
    for &(input, expected) in cases {
        buffer.clear();
        vis::escape_into(input, &mut buffer);
        assert_eq!(buffer.as_slice(), expected, "input={input:02x?}");
    }

    buffer.clear();
    buffer.extend_from_slice(b"display-message ");
    vis::escape_into(b"left\tright", &mut buffer);
    assert_eq!(buffer.as_slice(), b"display-message left\\tright");
}
