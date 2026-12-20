"""Build two offline crossover kits from synthetic inputs. No participant data is collected."""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile
from zipfile import ZipFile, ZipInfo

ROOT = Path(__file__).resolve().parents[1]
# Incident notes describe fictional deployments. The report only computes the
# two uninterrupted reference histories, never an observation of a restart.
CASES = {
    "X1": ("policy", 73, 21, 101, 4),
    "X2": ("unknown", 19, 83, 208, 0),
    "X3": ("queue", 67, 42, 105, 2),
    "Y1": ("receipt", 18, 63, 203, 3),
    "Y2": ("policy", 91, 38, 107, 0),
    "Y3": ("unknown", 32, 86, 202, 4),
}
INTRO = """离线试用 · 按 1、2、3 顺序独立作答，逐题计时。请勿查看仓库或其他材料。
每题从空簿开始。先读 observation.txt，再用同目录的逐笔 CSV 或浏览器打开的 HTML 判断。
CSV 按 seq 排序，new 为限价下单，amend_remaining 直接设置未成交余量。
同价先到先得。A 减量保位，B 减量排尾。相同 command_id 和内容再次到达时，
只返回第一次的回执。正确恢复必须保留队列和原始回执。maker 指成交的挂单。
报告的 A/B 均为连续执行的参考结果。合成买单属于假设，不能用来证明现场成交。

请在 answers.csv 记录每题用时、A/B 首次队列分歧的序号、首次成交分歧的序号和两位 maker。
再判断现场现象属于规则变化、恢复错误或信息不足，写下依据和缺少的证据。
无法确定请直接说明。请勿填写个人身份或真实交易数据。
"""
HEADER = "case,seconds,first_queue,first_trade,maker_A,maker_B,diagnosis,evidence,missing\n"


def incident(kind, first, second, cut):
    if kind == "policy":
        return (f"两次运行全程没有重启。配置记录分别为 A 和 B。末笔成交的挂单分别为 "
                f"#{first} 和 #{second}，收盘时该价位总量相同。")
    if kind == "unknown":
        return (f"两次运行末笔成交的挂单分别为 #{second} 和 #{first}。只保留了总量与成交，"
                "配置、重启记录与逐笔回执均缺失。")
    common = f"全程配置 B。第 {cut} 条后保存并立即恢复，期间无新输入。"
    if kind == "queue":
        return common + (f"保存前队首 #{second}，恢复后队首 #{first}。"
                         f"重试返回原回执 {cut}，末笔成交给 #{first}。")
    return common + (f"保存前后队首均为 #{second}。第 {cut+1} 条的回执标为首次执行，"
                     f"原始序号 {cut+1}。末笔成交给 #{second}。")


def make_case(path, case):
    kind, first, second, price, take = case
    commands = [f"1,new,{first},sell,{price},10,", f"2,new,{second},sell,{price},8,"]
    if take:
        commands.append(f"3,new,55,buy,{price},{take},")
    change = f"4,amend_remaining,{first},,,,4"
    commands.extend([change, change, f"6,new,56,buy,{price},1,"])
    cut = len(commands) - 2
    csv = "seq,command_id,operation,order_id,side,price,quantity,remaining\n"
    csv += "".join(f"{i},{row}\n" for i, row in enumerate(commands, 1))
    path.write_text(csv, encoding="utf8")
    html = subprocess.check_output(
        ["cargo", "run", "--quiet", "--locked", "--offline", "--", path, "--format", "html"],
        cwd=ROOT,
    ).decode("utf8")
    data = json.loads(html.split('<script type="application/json" id="data">')[1].split("</script>")[0])
    retry, fill = data["frames"][-2:]
    makers = [fill[k]["newTrades"][0]["maker"] for k in ("a", "b")]
    if (data["firstQueue"] != cut or data["firstTrade"] != cut + 2
            or makers != [str(first), str(second)]
            or not all(retry[k]["retry"] and retry[k]["source"] == cut for k in ("a", "b"))):
        raise ValueError(f"Unexpected reference trace for {path.name}")
    return {"orders.csv": csv, "review.html": html,
            "observation.txt": incident(kind, first, second, cut) + "\n"}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path, help="new output directory")
    out = parser.parse_args().out
    with tempfile.TemporaryDirectory() as tmp:
        cases = {key: make_case(Path(tmp) / f"{key}.csv", case) for key, case in CASES.items()}
    out.mkdir(parents=True, exist_ok=False)
    for reader, raw in (("1", "X"), ("2", "Y")):
        for group in ("X", "Y"):
            mode = "orders.csv" if group == raw else "review.html"
            files = {"START.txt": INTRO, "answers.csv": HEADER}
            for key, case in cases.items():
                if key.startswith(group):
                    files["answers.csv"] += key + "," * 8 + "\n"
                    for name in ("observation.txt", mode):
                        files[f"{key}/{name}"] = case[name]
            # Fixed ZIP timestamps keep the same inputs reproducible.
            with ZipFile(out / f"reader-{reader}-{group}.zip", "x") as kit:
                for name, value in files.items():
                    encoding = "utf-8-sig" if name == "answers.csv" else "utf8"
                    kit.writestr(ZipInfo(name), value.encode(encoding))
    print(f"Four offline trial packets written to {out}")


if __name__ == "__main__":
    main()
