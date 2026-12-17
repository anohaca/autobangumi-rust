#[cfg(test)]
mod tests {
    use crate::module::parser::analyser::raw_parser::raw_parser;
    use serde_json::Value;

    fn parse(content: &str) -> Value {
        let info = raw_parser(content).expect("raw parser should parse test title");

        serde_json::to_value(info).expect("raw parser result should serialize")
    }

    fn assert_string(info: &Value, field: &str, expected: &str) {
        assert_eq!(
            info.get(field).and_then(Value::as_str),
            Some(expected),
            "unexpected {field}"
        );
    }

    fn assert_number(info: &Value, field: &str, expected: f64) {
        let actual = info
            .get(field)
            .and_then(Value::as_f64)
            .expect("numeric parser field should exist");

        assert!(
            (actual - expected).abs() < f64::EPSILON,
            "unexpected {field}: expected {expected}, got {actual}"
        );
    }

    #[test]
    fn test_raw_parser() {
        let content = concat!(
            "[喵萌奶茶屋&LoliHouse] ",
            "鹿乃子乃子乃子虎视眈眈 / ",
            "Shikanoko Nokonoko Koshitantan\n",
            "- 01 [WebRip 1080p HEVC-10bit AAC]",
            "[简繁内封字幕]"
        );

        let info = parse(content);

        assert_string(&info, "group", "喵萌奶茶屋&LoliHouse");
        assert_string(&info, "title_zh", "鹿乃子乃子乃子虎视眈眈");
        assert_string(&info, "title_en", "Shikanoko Nokonoko Koshitantan");
        assert_string(&info, "resolution", "1080p");
        assert_number(&info, "episode", 1.0);
        assert_number(&info, "season", 1.0);

        let content = concat!(
            "[LoliHouse] ",
            "轮回七次的反派大小姐，在前敌国享受随心所欲的新婚生活\n",
            " / 7th Time Loop - 12 ",
            "[WebRip 1080p HEVC-10bit AAC]",
            "[简繁内封字幕][END]"
        );

        let info = parse(content);

        assert_string(&info, "group", "LoliHouse");
        assert_string(
            &info,
            "title_zh",
            "轮回七次的反派大小姐，在前敌国享受随心所欲的新婚生活",
        );
        assert_string(&info, "title_en", "7th Time Loop");
        assert_string(&info, "resolution", "1080p");
        assert_number(&info, "episode", 12.0);
        assert_number(&info, "season", 1.0);

        let content =
        "【幻樱字幕组】【4月新番】【古见同学有交流障碍症 第二季 Komi-san wa, Komyushou Desu. S02】【22】【GB_MP4】【1920X1080】";

        let info = parse(content);

        assert_string(&info, "title_en", "Komi-san wa, Komyushou Desu.");
        assert_string(&info, "resolution", "1920X1080");
        assert_number(&info, "episode", 22.0);
        assert_number(&info, "season", 2.0);

        let content = concat!(
            "[百冬练习组&LoliHouse] ",
            "BanG Dream! 少女乐团派对！☆PICO FEVER！ / ",
            "Garupa Pico: Fever! - 26 ",
            "[WebRip 1080p HEVC-10bit AAC]",
            "[简繁内封字幕][END] [101.69 MB]"
        );

        let info = parse(content);

        assert_string(&info, "group", "百冬练习组&LoliHouse");
        assert_string(&info, "title_zh", "BanG Dream! 少女乐团派对！☆PICO FEVER！");
        assert_string(&info, "resolution", "1080p");
        assert_number(&info, "episode", 26.0);
        assert_number(&info, "season", 1.0);

        let content =
        "【喵萌奶茶屋】★04月新番★[夏日重现/Summer Time Rendering][11][1080p][繁日双语][招募翻译]";

        let info = parse(content);

        assert_string(&info, "group", "喵萌奶茶屋");
        assert_string(&info, "title_en", "Summer Time Rendering");
        assert_string(&info, "resolution", "1080p");
        assert_number(&info, "episode", 11.0);
        assert_number(&info, "season", 1.0);

        let content = concat!(
            "[Lilith-Raws] ",
            "关于我在无意间被隔壁的天使变成废柴这件事 / ",
            "Otonari no Tenshi-sama - 09 ",
            "[Baha][WEB-DL][1080p][AVC AAC][CHT][MP4]"
        );

        let info = parse(content);

        assert_string(&info, "group", "Lilith-Raws");
        assert_string(
            &info,
            "title_zh",
            "关于我在无意间被隔壁的天使变成废柴这件事",
        );
        assert_string(&info, "title_en", "Otonari no Tenshi-sama");
        assert_string(&info, "resolution", "1080p");
        assert_number(&info, "episode", 9.0);
        assert_number(&info, "season", 1.0);

        let content =
            "[梦蓝字幕组]New Doraemon 哆啦A梦新番[747][2023.02.25][AVC][1080P][GB_JP][MP4]";

        let info = parse(content);

        assert_string(&info, "group", "梦蓝字幕组");
        assert_string(&info, "title_zh", "哆啦A梦新番");
        assert_string(&info, "title_en", "New Doraemon");
        assert_string(&info, "resolution", "1080P");
        assert_number(&info, "episode", 747.0);
        assert_number(&info, "season", 1.0);

        let content =
            "[织梦字幕组][尼尔：机械纪元 NieR Automata Ver1.1a][02集][1080P][AVC][简日双语]";

        let info = parse(content);

        assert_string(&info, "group", "织梦字幕组");
        assert_string(&info, "title_zh", "尼尔：机械纪元");
        assert_string(&info, "title_en", "NieR Automata Ver1.1a");
        assert_string(&info, "resolution", "1080P");
        assert_number(&info, "episode", 2.0);
        assert_number(&info, "season", 1.0);

        let content =
            "[MagicStar] 假面骑士Geats / 仮面ライダーギーツ EP33 [WEBDL] [1080p] [TTFC]【生】";

        let info = parse(content);

        assert_string(&info, "group", "MagicStar");
        assert_string(&info, "title_zh", "假面骑士Geats");
        assert_string(&info, "title_jp", "仮面ライダーギーツ");
        assert_string(&info, "resolution", "1080p");
        assert_number(&info, "episode", 33.0);
        assert_number(&info, "season", 1.0);

        let content =
        "【极影字幕社】★4月新番 天国大魔境 Tengoku Daimakyou 第05话 GB 720P MP4（字幕社招人内详）";

        let info = parse(content);

        assert_string(&info, "group", "极影字幕社");
        assert_string(&info, "title_zh", "天国大魔境");
        assert_string(&info, "title_en", "Tengoku Daimakyou");
        assert_string(&info, "resolution", "720P");
        assert_number(&info, "episode", 5.0);
        assert_number(&info, "season", 1.0);

        let content =
        "【喵萌奶茶屋】★07月新番★[银砂糖师与黑妖精 ~ Sugar Apple Fairy Tale ~][13][1080p][简日双语][招募翻译]";

        let info = parse(content);

        assert_string(&info, "group", "喵萌奶茶屋");
        assert_string(&info, "title_zh", "银砂糖师与黑妖精");
        assert_string(&info, "title_en", "~ Sugar Apple Fairy Tale ~");
        assert_string(&info, "resolution", "1080p");
        assert_number(&info, "episode", 13.0);
        assert_number(&info, "season", 1.0);

        let content =
            "[ANi]  16bit 的感动 ANOTHER LAYER - 01 [1080P][Baha][WEB-DL][AAC AVC][CHT][MP4]";

        let info = parse(content);

        assert_string(&info, "group", "ANi");
        assert_string(&info, "title_zh", "16bit 的感动 ANOTHER LAYER");
        assert_string(&info, "resolution", "1080P");
        assert_number(&info, "episode", 1.0);
        assert_number(&info, "season", 1.0);
    }
}
