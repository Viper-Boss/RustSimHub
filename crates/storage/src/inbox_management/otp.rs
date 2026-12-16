// SPDX-License-Identifier: AGPL-3.0-only
use std::ops::Range;

const MARKERS: &[&str] = &[
    "验证码",
    "短信校验码",
    "登录校验码",
    "注册校验码",
    "身份校验码",
    "动态密码",
    "动态口令",
    "登录动态码",
    "一次性密码",
    "一次性口令",
    "verification code",
    "security code",
    "one-time code",
    "one time code",
    "one-time password",
    "one time password",
    "one-time passcode",
    "one time passcode",
    "otp code",
    "otp",
];

const OTHER_PURPOSES: &[&str] = &[
    "取件",
    "快递",
    "代收",
    "配送",
    "签收",
    "提货",
    "收货",
    "核销",
    "付款",
    "支付",
    "交易",
    "订单",
    "优惠",
    "促销",
    "礼品",
    "pickup",
    "pick-up",
    "delivery",
    "shipping",
    "order",
    "coupon",
    "promo",
    "payment",
    "transaction",
    "card",
    "mastercard",
];

fn separator(c: char) -> bool {
    c.is_whitespace() || ":：=＝()（）[]【】\"'“”‘’「」".contains(c)
}

fn word_char(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || c == '_'
        || c.is_numeric()
        || matches!(c, 'Ａ'..='Ｚ' | 'ａ'..='ｚ' | '＿')
}

fn ends_with_label(text: &str, labels: &[&str]) -> bool {
    let text = text.trim_end_matches(separator);
    let text = text
        .strip_suffix("'s")
        .or_else(|| text.strip_suffix("’s"))
        .unwrap_or(text);
    labels.iter().any(|label| {
        text.strip_suffix(label)
            .is_some_and(|before| !label.is_ascii() || !before.ends_with(word_char))
    })
}

fn number_separator(c: char) -> bool {
    matches!(c, '/' | '-' | '.' | '／' | '－' | '．')
}

fn number_continues(text: &str) -> bool {
    let text = text.trim_start();
    let mut chars = text.chars();
    match chars.next() {
        Some(c) if c.is_numeric() => {
            let unit = text.trim_start_matches(char::is_numeric).trim_start();
            !["分钟", "秒", "小时", "minute", "second", "hour"]
                .iter()
                .any(|duration| unit.starts_with(duration))
        }
        Some(c) if number_separator(c) => chars.as_str().trim_start().starts_with(char::is_numeric),
        Some(',' | '，') => chars.as_str().starts_with(char::is_numeric),
        _ => false,
    }
}

fn number_precedes(text: &str) -> bool {
    let text = text.trim_end();
    let mut chars = text.chars();
    match chars.next_back() {
        Some(c) if c.is_numeric() => true,
        Some(c) if number_separator(c) => chars.as_str().trim_end().ends_with(char::is_numeric),
        Some(',' | '，') => chars.as_str().ends_with(char::is_numeric),
        _ => false,
    }
}

fn compact_date(code: &str) -> bool {
    if code.len() != 8 || !(code.starts_with("19") || code.starts_with("20")) {
        return false;
    }
    let month = &code[4..6];
    let day = &code[6..8];
    let Ok(year) = code[..4].parse::<u16>() else {
        return false;
    };
    let last = match month {
        "02" if year.is_multiple_of(4)
            && (!year.is_multiple_of(100) || year.is_multiple_of(400)) =>
        {
            "29"
        }
        "02" => "28",
        "04" | "06" | "09" | "11" => "30",
        _ => "31",
    };
    ("01"..="12").contains(&month) && ("01"..=last).contains(&day)
}

fn code_at_start(text: &str) -> Option<(&str, &str)> {
    let length = text.bytes().take_while(u8::is_ascii_digit).count();
    let (digits, suffix) = text.split_at(length);
    if !(4..=8).contains(&length)
        || suffix.starts_with(word_char)
        || number_continues(suffix)
        || suffix
            .trim_start()
            .starts_with(['年', '月', '日', '元', '圆', '块', '号'])
        || compact_date(digits)
    {
        return None;
    }
    Some((digits, suffix))
}

fn code_after(original: &str) -> Option<Range<usize>> {
    let text = original.trim_start_matches(separator);
    let text = ["如下", "是", "为", "is"]
        .iter()
        .find_map(|prefix| {
            text.strip_prefix(prefix)
                .filter(|rest| *prefix != "is" || !rest.starts_with(word_char))
        })
        .unwrap_or(text)
        .trim_start_matches(separator);
    let (digits, suffix) = code_at_start(text)?;
    let purpose =
        suffix.trim_start_matches(|c| separator(c) || matches!(c, ',' | '，' | '.' | '。'));
    for prefix in ["仅用于", "用于", "用来", "for "] {
        if let Some(value) = purpose.strip_prefix(prefix) {
            if OTHER_PURPOSES
                .iter()
                .any(|reason| value.starts_with(reason))
            {
                return None;
            }
        }
    }
    let start = original.len() - text.len();
    Some(start..start + digits.len())
}

fn code_before(text: &str) -> Option<Range<usize>> {
    let text = text.trim_end();
    let text = ["身份验证", "登录", "注册", "短信"]
        .iter()
        .find_map(|qualifier| text.strip_suffix(qualifier))
        .unwrap_or(text)
        .trim_end();
    let linked = ["是您的", "是你的", "是本次的", "is your", "is the"]
        .iter()
        .find_map(|glue| text.strip_suffix(glue));
    let separated = linked.unwrap_or(text);
    // A reverse association needs a connector or punctuation. A bare number
    // next to a later mention of a code can be an unrelated order number.
    let digits_end = separated.trim_end_matches(separator);
    if linked.is_none() && digits_end == separated.trim_end() {
        return None;
    }
    let start = digits_end
        .trim_end_matches(|c: char| c.is_ascii_digit())
        .len();
    let (prefix, digits) = digits_end.split_at(start);
    if prefix.ends_with(word_char)
        || number_precedes(prefix)
        || prefix.trim_end().ends_with(['￥', '¥', '$', '€', '£'])
        || ends_with_label(prefix, OTHER_PURPOSES)
        || ends_with_label(
            prefix,
            &[
                "订单号",
                "取件码",
                "支付码",
                "付款码",
                "手机号",
                "金额",
                "日期",
            ],
        )
    {
        return None;
    }
    code_at_start(digits)?;
    Some(start..digits_end.len())
}

/// Recognize a single code directly labelled in the original message.
/// Ambiguous notices remain in the inbox for manual review.
pub(super) fn otp_code(body: &str) -> Option<&str> {
    // ASCII folding preserves byte offsets, including those in Chinese text.
    let normalized = body.to_ascii_lowercase();
    let mut matched: Option<(usize, &str)> = None;
    for &marker in MARKERS {
        for (start, _) in normalized.match_indices(marker) {
            let before = &normalized[..start];
            let after = &normalized[start + marker.len()..];
            if (marker.is_ascii() && (before.ends_with(word_char) || after.starts_with(word_char)))
                || ends_with_label(before, OTHER_PURPOSES)
            {
                continue;
            }
            for (relative, offset) in [
                (code_after(after), start + marker.len()),
                (code_before(before), 0),
            ] {
                let Some(range) = relative else { continue };
                let position = offset + range.start;
                let candidate = &body[position..offset + range.end];
                if let Some((first, code)) = matched {
                    if code != candidate {
                        return None;
                    }
                    if first <= position {
                        continue;
                    }
                }
                matched = Some((position, candidate));
            }
        }
    }
    matched.map(|(_, code)| code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicitly_labelled_codes_in_chinese_and_english() {
        for (body, expected) in [
            ("【美团】1126（注册验证码，请完成验证）", "1126"),
            ("【中国联通】您的验证码是 482916，请勿泄露。", "482916"),
            ("验证码为：001234，五分钟内有效。", "001234"),
            ("验证码482916请勿泄露", "482916"),
            ("验证码 192883 5分钟内有效", "192883"),
            ("【测试】531879 是您的登录验证码。", "531879"),
            ("动态密码（12345678）", "12345678"),
            (
                "Your VERIFICATION CODE is: 008712. Do not share it.",
                "008712",
            ),
            ("73129 is your one-time code.", "73129"),
            ("One time password: 0000", "0000"),
            ("OTP: 845913 5 minutes to use", "845913"),
            ("OTP code: 194637", "194637"),
            ("Security code: [918243]", "918243"),
            ("OTP: 831729; verification code: 831729", "831729"),
        ] {
            let actual = otp_code(body);
            assert_eq!(actual, Some(expected), "{body}");
            assert!(std::ptr::eq(
                actual.unwrap().as_ptr(),
                body[body.find(expected).unwrap()..].as_ptr()
            ));
        }
    }

    #[test]
    fn ordinary_numbers_and_ambiguous_messages_are_preserved() {
        for body in [
            "",
            "订单号 482916，感谢购买。",
            "Promo code: 482916",
            "code: 482916",
            "您的取件码是 482916",
            "取件验证码 482916",
            "验证码 482916 用于取件",
            "付款验证码 482916",
            "信用卡 CVV: 482916",
            "Card security code: 482916",
            "Card’s security code: 4829",
            "Shipping verification code: 482916",
            "Verification code: 482916 for pickup",
            "验证码 482916。用于取件",
            "验证码请勿泄露。订单 482916。",
            "订单号 482916 验证码已失效。",
            "订单号 482916（验证码说明）",
            "验证码 13800138000",
            "验证码 482916372",
            "验证码 X482916Y",
            "验证码 482916AB",
            "验证码 482916５",
            "验证码 482916Ａ",
            "验证码 2026年12月13日",
            "验证码 2026-12-13",
            "验证码 20261213",
            "验证码 1234.56 元",
            "验证码 1234元",
            "验证码 1234-5678",
            "验证码 1234 5678",
            "验证码 1234,5678",
            "1234 5678（注册验证码）",
            "2026-12-13（验证码说明）",
            "071125 和验证码 824916 不是同一个码；旧验证码 328916",
            "otpish 482916",
        ] {
            assert_eq!(otp_code(body), None, "{body}");
        }
    }

    #[test]
    fn code_after_a_long_notice_uses_full_body() {
        let body = format!(
            "{}您的验证码是 628419，请勿泄露给他人。",
            "说明。".repeat(90)
        );
        assert_eq!(otp_code(&body), Some("628419"));
    }
}
