//! Built-in curated seed dictionary of iconic Go professionals, historical
//! masters, and AI engines (IDs strictly in `1..=999_999`).

use crate::schema::PlayerEntity;

#[derive(Debug, Clone)]
pub struct SeedPlayerSpec {
    pub entity: PlayerEntity,
    pub extra_aliases: &'static [&'static str],
}

#[allow(clippy::too_many_arguments)]
fn p(
    id: u32,
    zh_hans: &str,
    zh_hant: &str,
    ja: &str,
    ko: &str,
    en: &str,
    country: &str,
    active_from: u16,
    active_to: u16,
    extra_aliases: &'static [&'static str],
) -> SeedPlayerSpec {
    let opt = |s: &str| (!s.is_empty()).then(|| s.to_string());
    let canonical = if !zh_hans.is_empty() {
        zh_hans
    } else if !en.is_empty() {
        en
    } else {
        ja
    };
    SeedPlayerSpec {
        entity: PlayerEntity {
            player_id: id,
            canonical_name: canonical.to_string(),
            zh_hans: opt(zh_hans),
            zh_hant: opt(zh_hant),
            ja: opt(ja),
            ko: opt(ko),
            en: opt(en),
            country: country.to_string(),
            active_from: (active_from > 0).then_some(active_from),
            active_to: (active_to > 0).then_some(active_to),
            custom_aliases: Vec::new(),
        },
        extra_aliases,
    }
}

/// Curated seed dictionary (never conflicts with dynamic IDs `>= 1_000_000`).
pub fn seed_players() -> Vec<SeedPlayerSpec> {
    vec![
        // --- Modern Korean champions ---
        p(1, "申真谞", "申真諝", "申眞諝", "신진서", "Shin Jinseo", "KR", 2012, 2040, &["Shin Jin-seo", "Jinseo Shin", "Shin Jin Suh", "natsu88"]),
        p(2, "朴廷桓", "朴廷桓", "朴廷桓", "박정환", "Park Junghwan", "KR", 2006, 2040, &["Park Jeong-hwan", "Park Jeonghwan", "Park Jung-hwan", "pjh"]),
        p(3, "李世石", "李世乭", "李世乭", "이세돌", "Lee Sedol", "KR", 1995, 2020, &["Lee Se-dol", "Yi Sedol", "李世乭"]),
        p(4, "李昌镐", "李昌鎬", "李昌鎬", "이창호", "Lee Changho", "KR", 1986, 2035, &["Lee Chang-ho", "Yi Changho", "石佛"]),
        p(5, "曹薰铉", "曹薰鉉", "曹薰鉉", "조훈현", "Cho Hunhyun", "KR", 1962, 2025, &["Cho Hun-hyun", "Cho Hoonhyun"]),
        p(6, "卞相壹", "卞相壹", "卞相壹", "변상일", "Byun Sangil", "KR", 2012, 2040, &["Byun Sang-il", "Byeon Sangil"]),
        p(7, "申旻埈", "申旻埈", "申旻埈", "신민준", "Shin Minjun", "KR", 2012, 2040, &["Shin Min-jun", "Shin Minjoon"]),
        p(8, "金志锡", "金志錫", "金志錫", "김지석", "Kim Jiseok", "KR", 2003, 2040, &["Kim Ji-seok", "Kim Jisuk"]),
        p(9, "姜东润", "姜東潤", "姜東潤", "강동윤", "Kang Dongyun", "KR", 2002, 2040, &["Kang Dong-yun", "Kang Dongyoon"]),
        p(10, "元晟溱", "元晟溱", "元晟溱", "원성진", "Won Seongjin", "KR", 1998, 2038, &["Won Seong-jin", "Won Sungjin"]),
        p(11, "朴永训", "朴永訓", "朴永訓", "박영훈", "Park Yeonghun", "KR", 1999, 2038, &["Park Younghoon", "Park Young-hoon", "Park Yeong-hun"]),
        p(12, "崔精", "崔精", "崔精", "최정", "Choi Jeong", "KR", 2010, 2040, &["Choi Jung"]),
        p(13, "金恩持", "金恩持", "金恩持", "김은지", "Kim Eunji", "KR", 2020, 2045, &["Kim Eun-ji"]),
        p(14, "安成浚", "安成浚", "安成浚", "안성준", "An Sungjoon", "KR", 2008, 2040, &["An Seong-jun", "An Sung-joon"]),
        p(15, "李东勋", "李東勳", "李東勳", "이동훈", "Lee Donghoon", "KR", 2011, 2040, &["Lee Dong-hun", "Lee Dong-hoon"]),
        p(16, "罗玄", "羅玄", "羅玄", "나현", "Na Hyun", "KR", 2010, 2040, &["Na Hyeon"]),
        p(17, "睦镇硕", "睦鎮碩", "睦鎮碩", "목진석", "Mok Jinseok", "KR", 1994, 2035, &["Mok Jin-seok"]),
        p(18, "刘昌赫", "劉昌赫", "劉昌赫", "유창혁", "Yoo Changhyuk", "KR", 1984, 2030, &["Yoo Chang-hyuk", "Yu Changhyeok"]),
        p(19, "徐奉洙", "徐奉洙", "徐奉洙", "서봉수", "Seo Bongsoo", "KR", 1970, 2025, &["Seo Bong-su", "Seo Bong-soo"]),
        p(20, "金明训", "金明訓", "金明訓", "김명훈", "Kim Myeonghoon", "KR", 2014, 2040, &["Kim Myounghoon", "Kim Myung-hoon"]),
        p(21, "安国铉", "安國鉉", "安國鉉", "안국현", "An Kukhyun", "KR", 2009, 2040, &["Ahn Kuk-hyun", "An Gukhyeon"]),
        p(22, "薛铉准", "薛鉉準", "薛鉉準", "설현준", "Seol Hyunjun", "KR", 2013, 2040, &["Seol Hyeon-jun"]),
        p(23, "崔哲瀚", "崔哲瀚", "崔哲瀚", "최철한", "Choi Cheolhan", "KR", 1997, 2035, &["Choi Chul-han", "Choi Cheol-han"]),
        p(24, "赵汉乘", "趙漢乘", "趙漢乘", "조한승", "Cho Hanseung", "KR", 1995, 2035, &["Cho Han-seung"]),
        p(25, "吴侑珍", "吳侑珍", "吳侑珍", "오유진", "Oh Yujin", "KR", 2012, 2040, &["Oh Yu-jin", "O Yujin"]),
        // Intentional homonym pair: female Lee Jihyun (1979-) vs male Lee Jihyun (1992-)
        p(26, "李知炫", "李知炫", "李知炫", "이지현", "Lee Jihyun", "KR", 1997, 2008, &["Yi Jihyun"]),
        p(27, "李志贤", "李志賢", "李志賢", "이지현", "Lee Jihyun", "KR", 2010, 2040, &["Lee Ji-hyun", "Yi Jihyun"]),
        // --- Modern Chinese champions & masters ---
        p(28, "柯洁", "柯潔", "柯潔", "커제", "Ke Jie", "CN", 2008, 2040, &["潜伏", "Qianfu", "KeJie"]),
        p(29, "古力", "古力", "古力", "구리", "Gu Li", "CN", 1995, 2030, &["GuLi"]),
        p(30, "聂卫平", "聶衛平", "聶衛平", "녜웨이핑", "Nie Weiping", "CN", 1973, 2025, &["Nie Wei-ping"]),
        p(31, "马晓春", "馬曉春", "馬曉春", "마샤오춘", "Ma Xiaochun", "CN", 1978, 2020, &["Ma Xiao-chun"]),
        p(32, "常昊", "常昊", "常昊", "창하오", "Chang Hao", "CN", 1986, 2025, &[]),
        p(33, "孔杰", "孔傑", "孔傑", "콩제", "Kong Jie", "CN", 1994, 2025, &[]),
        p(34, "陈耀烨", "陳耀燁", "陳耀燁", "천야오예", "Chen Yaoye", "CN", 2000, 2038, &[]),
        p(35, "周睿羊", "周睿羊", "周睿羊", "저우루이양", "Zhou Ruiyang", "CN", 2002, 2038, &[]),
        p(36, "唐韦星", "唐韋星", "唐韋星", "탕웨이싱", "Tang Weixing", "CN", 2006, 2040, &[]),
        p(37, "芈昱廷", "羋昱廷", "羋昱廷", "미위팅", "Mi Yuting", "CN", 2007, 2040, &["羋昱廷"]),
        p(38, "时越", "時越", "時越", "스웨", "Shi Yue", "CN", 2003, 2040, &[]),
        p(39, "范廷钰", "范廷鈺", "范廷鈺", "판팅위", "Fan Tingyu", "CN", 2008, 2040, &["范廷鈺"]),
        p(40, "连笑", "連笑", "連笑", "롄샤오", "Lian Xiao", "CN", 2007, 2040, &[]),
        p(41, "辜梓豪", "辜梓豪", "辜梓豪", "구쯔하오", "Gu Zihao", "CN", 2010, 2040, &[]),
        p(42, "杨鼎新", "楊鼎新", "楊鼎新", "양딩신", "Yang Dingxin", "CN", 2008, 2040, &[]),
        p(43, "丁浩", "丁浩", "丁浩", "딩하오", "Ding Hao", "CN", 2013, 2045, &[]),
        p(44, "王星昊", "王星昊", "王星昊", "왕싱하오", "Wang Xinghao", "CN", 2016, 2045, &[]),
        p(45, "谢科", "謝科", "謝科", "셰커", "Xie Ke", "CN", 2013, 2045, &[]),
        p(46, "李轩豪", "李軒豪", "李軒豪", "리쉬안하오", "Li Xuanhao", "CN", 2008, 2040, &[]),
        p(47, "党毅飞", "黨毅飛", "黨毅飛", "당이페이", "Dang Yifei", "CN", 2007, 2040, &[]),
        p(48, "檀啸", "檀嘯", "檀嘯", "탄샤오", "Tan Xiao", "CN", 2004, 2040, &[]),
        p(49, "柁嘉熹", "柁嘉熹", "柁嘉熹", "퉈자시", "Tuo Jiaxi", "CN", 2002, 2038, &[]),
        p(50, "江维杰", "江維傑", "江維傑", "장웨이제", "Jiang Weijie", "CN", 2005, 2040, &[]),
        p(51, "范蕴若", "范蘊若", "范蘊若", "판윈뤄", "Fan Yunruo", "CN", 2009, 2020, &[]),
        p(52, "谢尔豪", "謝爾豪", "謝爾豪", "셰얼하오", "Xie Erhao", "CN", 2011, 2040, &[]),
        p(53, "李钦诚", "李欽誠", "李欽誠", "리친청", "Li Qincheng", "CN", 2009, 2040, &[]),
        p(54, "赵晨宇", "趙晨宇", "趙晨宇", "자오천위", "Zhao Chenyu", "CN", 2011, 2040, &[]),
        p(55, "彭立尧", "彭立堯", "彭立堯", "펑리야오", "Peng Liyao", "CN", 2004, 2040, &[]),
        p(56, "周俊勋", "周俊勳", "周俊勳", "저우쥔쉰", "Zhou Junxun", "TW", 1993, 2030, &["Chou Chun-hsun"]),
        p(57, "许皓鋐", "許皓鋐", "許皓鋐", "쉬하오훙", "Xu Haohong", "TW", 2012, 2045, &["Hsu Hao-hung"]),
        p(58, "於之莹", "於之瑩", "於之瑩", "위즈잉", "Yu Zhiying", "CN", 2010, 2040, &["于之莹"]),
        p(59, "芮乃伟", "芮迺偉", "芮迺偉", "루이나이웨이", "Rui Naiwei", "CN", 1978, 2035, &["芮乃偉"]),
        p(60, "周泓余", "周泓餘", "周泓餘", "저우훙위", "Zhou Hongyu", "CN", 2015, 2045, &[]),
        // Safety test pro whose surname literally contains "段"
        p(61, "段荣", "段榮", "段榮", "단융", "Duan Rong", "CN", 1991, 2035, &[]),
        p(62, "俞斌", "俞斌", "俞斌", "위빈", "Yu Bin", "CN", 1982, 2025, &[]),
        p(63, "罗洗河", "羅洗河", "羅洗河", "뤄시허", "Luo Xihe", "CN", 1989, 2030, &[]),
        p(64, "王磊", "王磊", "王磊", "왕레이", "Wang Lei", "CN", 1989, 2030, &[]),
        p(65, "邵炜刚", "邵煒剛", "邵煒剛", "사오웨이강", "Shao Weigang", "CN", 1986, 2025, &[]),
        p(66, "刘小光", "劉小光", "劉小光", "류샤오광", "Liu Xiaoguang", "CN", 1977, 2025, &[]),
        p(67, "曹大元", "曹大元", "曹大元", "차오다위안", "Cao Dayuan", "CN", 1977, 2025, &[]),
        p(68, "钱宇平", "錢宇平", "錢宇平", "첸위핑", "Qian Yuping", "CN", 1977, 1995, &[]),
        p(69, "江铸久", "江鑄久", "江鑄久", "장주주", "Jiang Zhujiu", "CN", 1976, 2030, &[]),
        p(70, "陈祖德", "陳祖德", "陳祖德", "천주더", "Chen Zude", "CN", 1959, 2012, &[]),
        // --- Modern & classic Japanese masters ---
        p(71, "井山裕太", "井山裕太", "井山裕太", "이야마 유타", "Iyama Yuta", "JP", 2002, 2045, &["本因坊文裕", "Yuta Iyama"]),
        p(72, "一力辽", "一力遼", "一力遼", "이치리키 료", "Ichiriki Ryo", "JP", 2010, 2045, &["Ichiriki Ryō", "Ryo Ichiriki"]),
        p(73, "芝野虎丸", "芝野虎丸", "芝野虎丸", "시바노 도라마루", "Shibano Toramaru", "JP", 2014, 2045, &["Toramaru Shibano"]),
        p(74, "许家元", "許家元", "許家元", "쉬자위안", "Kyo Kagen", "JP", 2013, 2045, &["Hsu Chia-yuan"]),
        p(75, "赵治勋", "趙治勳", "趙治勲", "조치훈", "Cho Chikun", "JP", 1968, 2035, &["Cho Chi-kun"]),
        p(76, "小林光一", "小林光一", "小林光一", "고바야시 고이치", "Kobayashi Koichi", "JP", 1967, 2025, &["Koichi Kobayashi"]),
        p(77, "武宫正树", "武宮正樹", "武宮正樹", "다케미야 마사키", "Takemiya Masaki", "JP", 1965, 2025, &["Masaki Takemiya"]),
        p(78, "加藤正夫", "加藤正夫", "加藤正夫", "가토 마사오", "Kato Masao", "JP", 1964, 2004, &["Masao Kato"]),
        p(79, "大竹英雄", "大竹英雄", "大竹英雄", "오타케 히데오", "Otake Hideo", "JP", 1956, 2015, &["Hideo Otake"]),
        p(80, "林海峰", "林海峰", "林海峰", "린하이펑", "Rin Kaiho", "JP", 1955, 2020, &["Lin Haifeng"]),
        p(81, "藤泽秀行", "藤澤秀行", "藤沢秀行", "후지사와 슈코", "Fujisawa Hideyuki", "JP", 1940, 1998, &["Fujisawa Shuko"]),
        p(82, "坂田荣男", "坂田榮男", "坂田栄男", "사카타 에이오", "Sakata Eio", "JP", 1935, 2000, &["Eio Sakata"]),
        p(83, "高川格", "高川格", "高川格", "다카가와 가쿠", "Takagawa Kaku", "JP", 1928, 1986, &["Takagawa Shukaku"]),
        p(84, "吴清源", "吳清源", "呉清源", "우칭위안", "Go Seigen", "JP", 1924, 1984, &["Wu Qingyuan", "呉清源"]),
        p(85, "木谷实", "木谷實", "木谷実", "기타니 미노루", "Kitani Minoru", "JP", 1924, 1975, &["Minoru Kitani"]),
        p(86, "张栩", "張栩", "張栩", "장쉬", "Cho U", "JP", 1994, 2040, &["Chang Hsu"]),
        p(87, "山下敬吾", "山下敬吾", "山下敬吾", "야마시타 게이고", "Yamashita Keigo", "JP", 1993, 2040, &[]),
        p(88, "高尾绅路", "高尾紳路", "高尾紳路", "다카오 신지", "Takao Shinji", "JP", 1991, 2040, &[]),
        p(89, "羽根直树", "羽根直樹", "羽根直樹", "하네 나오키", "Hane Naoki", "JP", 1991, 2040, &[]),
        p(90, "依田纪基", "依田紀基", "依田紀基", "요다 노리모토", "Yoda Norimoto", "JP", 1980, 2035, &[]),
        p(91, "河野临", "河野臨", "河野臨", "고노 린", "Kono Rin", "JP", 1994, 2040, &[]),
        p(92, "结城聪", "結城聰", "結城聰", "유키 사토시", "Yuki Satoshi", "JP", 1984, 2035, &[]),
        p(93, "小林觉", "小林覺", "小林覚", "고바야시 사토루", "Kobayashi Satoru", "JP", 1974, 2030, &[]),
        p(94, "仲邑堇", "仲邑菫", "仲邑菫", "나카무라 스미레", "Nakamura Sumire", "JP", 2019, 2045, &["Sumire Nakamura"]),
        p(95, "藤泽里菜", "藤澤里菜", "藤沢里菜", "후지사와 리나", "Fujisawa Rina", "JP", 2010, 2045, &[]),
        p(96, "上野爱咲美", "上野愛咲美", "上野愛咲美", "우에노 아사미", "Ueno Asami", "JP", 2016, 2045, &[]),
        // --- Historical legends ---
        p(97, "本因坊秀策", "本因坊秀策", "本因坊秀策", "혼인보 슈사쿠", "Honinbo Shusaku", "JP", 1840, 1862, &["Shusaku", "桑原虎次郎"]),
        p(98, "本因坊道策", "本因坊道策", "本因坊道策", "혼인보 도사쿠", "Honinbo Dosaku", "JP", 1660, 1702, &["Dosaku"]),
        p(99, "本因坊丈和", "本因坊丈和", "本因坊丈和", "혼인보 조와", "Honinbo Jowa", "JP", 1805, 1847, &["Jowa"]),
        p(100, "本因坊秀和", "本因坊秀和", "本因坊秀和", "혼인보 슈와", "Honinbo Shuwa", "JP", 1835, 1873, &["Shuwa"]),
        p(101, "本因坊秀荣", "本因坊秀榮", "本因坊秀栄", "혼인보 슈에이", "Honinbo Shuei", "JP", 1870, 1907, &["Shuei"]),
        p(102, "黄龙士", "黃龍士", "黄龍士", "황룡사", "Huang Longshi", "CN", 1665, 1700, &["黄虬"]),
        p(103, "范西屏", "范西屏", "范西屏", "범서병", "Fan Xiping", "CN", 1720, 1769, &[]),
        p(104, "施襄夏", "施襄夏", "施襄夏", "시양하", "Shi Xiangxia", "CN", 1720, 1771, &["施定庵"]),
        // --- AI engines ---
        p(105, "AlphaGo", "AlphaGo", "AlphaGo", "알파고", "AlphaGo", "AI", 2015, 2018, &["Master(P)", "AlphaGo Master", "Magister", "AlphaGo Lee", "AlphaGo Zero", "AlphaGo Fan"]),
        p(106, "绝艺", "絕藝", "絶芸", "절예", "FineArt", "AI", 2016, 2040, &["Fine Art", "Jueyi"]),
        p(107, "星阵", "星陣", "星陣", "성진", "Golaxy", "AI", 2018, 2040, &["星阵围棋", "Xingzhen"]),
        p(108, "KataGo", "KataGo", "KataGo", "KataGo", "KataGo", "AI", 2019, 2050, &[]),
        p(109, "Leela Zero", "Leela Zero", "Leela Zero", "Leela Zero", "Leela Zero", "AI", 2017, 2035, &["LeelaZero"]),
        p(110, "DeepZenGo", "DeepZenGo", "DeepZenGo", "DeepZenGo", "DeepZenGo", "AI", 2016, 2019, &["Zen"]),
    ]
}
