// キーワード検索。search-data.js の helpPages(ページの並び)から、入力した語をすべて含む見出しを探して並べる。
"use strict";

{
  const LIMIT = 100;
  const BEFORE = 30;
  const EXCERPT = 120;

  // 比べるための形: 全角半角・大文字小文字・ひらがなとカタカナをそろえる。
  // map は、そろえた文字列の位置から元の文字列の位置を引く
  const fold = (text) => {
    let out = "";
    const map = [];
    let i = 0;
    while (i < text.length) {
      let end = i + (text.codePointAt(i) > 0xffff ? 2 : 1);
      // 半角カタカナの濁点・半濁点は、前の文字と合わせて 1 文字にする
      const next = text.charCodeAt(end);
      if (/[\uff66-\uff9d]/.test(text[i]) && (next === 0xff9e || next === 0xff9f)) {
        end += 1;
      }
      for (const unit of text.slice(i, end).normalize("NFKC").toLowerCase().split("")) {
        const code = unit.charCodeAt(0);
        out += code >= 0x30a1 && code <= 0x30f6 ? String.fromCharCode(code - 0x60) : unit;
        map.push(i);
      }
      i = end;
    }
    map.push(text.length);
    return { text: out, map };
  };

  const sections = [];
  for (const page of helpPages) {
    for (const section of page.sections) {
      sections.push({
        link: section.id ? page.file + "#" + section.id : page.file,
        title: section.title ? page.title + " ▸ " + section.title : page.title,
        head: fold(page.title + " " + section.title).text,
        body: section.text,
        folded: null,
      });
    }
  }

  const find = (words) => {
    const inHead = [];
    const inBody = [];
    for (const s of sections) {
      s.folded ??= fold(s.body);
      if (!words.every((w) => s.head.includes(w) || s.folded.text.includes(w))) {
        continue;
      }
      (words.some((w) => s.head.includes(w)) ? inHead : inBody).push(s);
    }
    return inHead.concat(inBody);
  };

  // 当たった所の前後の文。語は <mark> で囲む
  const excerpt = (s, words) => {
    const p = document.createElement("p");
    const { text, map } = s.folded;
    const hits = words.map((w) => text.indexOf(w)).filter((at) => at >= 0);
    const from = Math.max(0, (hits.length ? Math.min(...hits) : 0) - BEFORE);
    const to = Math.min(text.length, from + EXCERPT);
    if (from > 0) {
      p.append("…");
    }
    let at = from;
    while (at < to) {
      let start = to;
      let end = to;
      for (const w of words) {
        const found = text.indexOf(w, at);
        if (found >= 0 && (found < start || (found === start && found + w.length > end))) {
          start = found;
          end = found + w.length;
        }
      }
      p.append(s.body.slice(map[at], map[start]));
      if (start < to) {
        const mark = document.createElement("mark");
        mark.textContent = s.body.slice(map[start], map[end]);
        p.append(mark);
      }
      at = end;
    }
    if (at < text.length) {
      p.append("…");
    }
    return p;
  };

  const input = document.getElementById("query");
  const status = document.getElementById("status");
  const results = document.getElementById("results");

  const show = () => {
    const words = fold(input.value).text.split(/\s+/).filter(Boolean);
    results.replaceChildren();
    if (words.length === 0) {
      status.textContent = "";
      return;
    }
    const found = find(words);
    if (found.length === 0) {
      status.textContent = status.dataset.none;
      return;
    }
    status.textContent = (found.length > LIMIT ? status.dataset.over : status.dataset.count)
      .replace("{0}", found.length)
      .replace("{1}", LIMIT);
    for (const s of found.slice(0, LIMIT)) {
      const item = document.createElement("li");
      const link = document.createElement("a");
      link.href = s.link;
      link.textContent = s.title;
      item.append(link, excerpt(s, words));
      results.append(item);
    }
  };

  input.addEventListener("input", show);
  // 結果のページから戻ったとき、ブラウザーが残した語でもう一度出す
  window.addEventListener("pageshow", show);
  input.focus();
}
