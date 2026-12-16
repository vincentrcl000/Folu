//! 生成一份**与医生真实登记表同形**的样本 xlsx：跨列标题行 + 纵向合并单元格。
//!
//! 用法：`cargo run --example gen_real_sheet -- <输出路径>`
//!
//! 真表（用户提供）的列：`病人姓名 | 报告时间 | 病人号 | 门诊号 | 电话号码 | 回访时间 | 回访反馈 | 报告结论`

use rust_xlsxwriter::{Format, FormatAlign, Workbook};

fn phone(n: u32) -> String {
    format!("{}{}{:04}", "138", "0013", n)
}

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| {
        eprintln!("用法: gen_real_sheet <输出路径.xlsx>");
        std::process::exit(2);
    });

    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    let center = Format::new().set_align(FormatAlign::Center);

    // 第 1 行：跨列标题（合并 A1:H1）—— 必须被跳过
    ws.merge_range(
        0,
        0,
        0,
        7,
        "2024年1月1日—2026年10月22日萎缩性胃炎C-3、C级名单（2026年无复诊记录）",
        &center,
    )
    .unwrap();

    // 第 2 行：表头
    let headers = [
        "病人姓名", "报告时间", "病人号", "门诊号", "电话号码", "回访时间", "回访反馈", "报告结论",
    ];
    for (i, h) in headers.iter().enumerate() {
        ws.write_string(1, i as u16, *h).unwrap();
    }

    // 第 3-4 行：张兴荣的两份报告（姓名 / 病人号 / 电话纵向合并）
    ws.write_string(2, 0, "张兴荣").unwrap();
    ws.write_string(2, 1, "2024/6/6").unwrap();
    ws.write_string(2, 2, "5000588065").unwrap();
    ws.write_string(2, 3, "D1712842").unwrap();
    ws.write_string(2, 4, &phone(1)).unwrap();
    ws.write_string(2, 7, "慢性萎缩性胃炎O1 胃窦溃疡（H1期）").unwrap();

    ws.write_string(3, 1, "2025/2/13").unwrap();
    ws.write_string(3, 3, "D3046412").unwrap();
    ws.write_string(3, 5, "2025/2/18").unwrap(); // 已回访
    ws.write_string(3, 6, "已电话回访，症状平稳，嘱 3 个月后复查胃镜").unwrap();
    ws.write_string(3, 7, "慢性萎缩性胃炎（O1） 胃窦溃疡（S2期） 慢性浅表性胃炎伴胆汁反流")
        .unwrap();

    // 第 5 行：张秀清
    ws.write_string(4, 0, "张秀清").unwrap();
    ws.write_string(4, 1, "2025/2/28").unwrap();
    ws.write_string(4, 2, "5000895907").unwrap();
    ws.write_string(4, 3, "D3120172").unwrap();
    ws.write_string(4, 4, &phone(2)).unwrap();
    ws.write_string(4, 7, "胃底隆起性病变 胃角溃疡（S2期） 慢性萎缩性胃炎（C-3）伴肠化").unwrap();

    // 第 6 行：王建华（未接通一次）
    ws.write_string(5, 0, "王建华").unwrap();
    ws.write_string(5, 1, "2025/3/12").unwrap();
    ws.write_string(5, 2, "5000712345").unwrap();
    ws.write_string(5, 3, "D3201234").unwrap();
    ws.write_string(5, 4, &phone(3)).unwrap();
    ws.write_string(5, 7, "慢性萎缩性胃炎（C-3） 肠上皮化生").unwrap();

    // 合并：A3:A4 / C3:C4 / E3:E4
    ws.merge_range(2, 0, 3, 0, "张兴荣", &center).unwrap();
    ws.merge_range(2, 2, 3, 2, "5000588065", &center).unwrap();
    ws.merge_range(2, 4, 3, 4, &phone(1), &center).unwrap();

    wb.save(&out).unwrap();
    println!("已生成：{out}（4 行数据，其中张兴荣 2 份报告）");
}
