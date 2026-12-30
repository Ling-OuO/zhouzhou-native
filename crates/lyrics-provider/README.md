# zhouzhou-lyrics-provider

按规范化歌名与歌手查询歌曲元数据、真实时长和同步歌词的独立 Provider。

## 来源与协议

- **网易云音乐**
  - 搜索：`GET https://music.163.com/api/search/get/web?s=<歌名 歌手>&type=1&limit=100&offset=0`
  - 歌曲详情（按已有 ID）：`GET https://music.163.com/api/song/detail/?id=<id>&ids=[<id>]`
  - 歌词：`GET https://music.163.com/api/song/lyric?id=<id>&lv=1&kv=1&tv=-1`
  - 仅用于匹配歌曲 metadata、真实 `duration`（毫秒）和 LRC 歌词回退，不下载音频。
- **AMLL TTML DB**（`https://github.com/amll-dev/amll-ttml-db`）
  - 官方直链：`https://raw.githubusercontent.com/amll-dev/amll-ttml-db/refs/heads/main/ncm-lyrics/<ncmId>.ttml`
  - AMLL Hub：`https://api.amllhub.bikonoo.com/api/v1/lyrics/ncm-lyrics/<ncmId>.ttml`
  - AMLL Hub 搜索：`https://api.amllhub.bikonoo.com/api/v1/search?q=<歌名 歌手>&field=all&limit=20`
  - 原始歌词：`https://api.amllhub.bikonoo.com/api/v1/lyrics/raw-lyrics/<rawLyricFile>`
  - 其他镜像：SteveXMH、Dimeta、GDBA（见 `ProviderConfig::default`）。
  - 解析 TTML `<p begin/end>`、逐词 `<span begin/end>`、`<amll:meta>`、`x-translation` / `x-roman`。

## 约束

- 只接受标题与歌手同时可信的候选；不会仅凭同名歌曲硬配。
- 网易云搜索最多 100 条，按标题、歌手、已有真实时长综合评分。
- 请求带独立超时与总查询预算，按来源限速（网易云 250ms、AMLL 200ms）。
- 命中缓存 6 小时，未命中缓存 30 分钟，最多 256 条；并发同 key 合并查询。
- 歌词优先 AMLL TTML（逐词），缺失时回退网易云 LRC（逐行），每次尝试记录来源与状态。
- 歌曲时长只取本地已有值或网易云 metadata 的真实毫秒数；查不到返回 `unknown`，绝不使用默认 4:00 伪造。
- 不下载、不转存、不播放音频。
