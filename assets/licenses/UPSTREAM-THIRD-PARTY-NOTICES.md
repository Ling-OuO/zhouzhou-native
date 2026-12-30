# Third-party notices / 第三方声明

本项目自有代码使用根目录 `LICENSE` 的 MIT 许可证。下列第三方内容保留各自许可证，不属于 MIT 授权范围。具体条款以各上游发布页/包内文件为准。

## DyHub（submodule）

- 来源：https://github.com/ymstar/dyhub （上游 `origin`），固定提交 `441276b`。
- 许可证：MIT；完整文本见 submodule 内 `LICENSE`。
- submodule 内 `third_party/douyin-sign` 另有许可证（AGPL-3.0，上游 `saermart/DouyinLiveWebFetcher`），详见该目录的 `README.md`。
- submodule 内的 node_modules、data 登录资料、构建缓存不进入本仓库。

## 字体（`使用/server/fonts/`）

| 字体 | 文件 | 来源/许可 |
| --- | --- | --- |
| 站酷快乐体 | ZCOOLKuaiLe-Regular.ttf | 站酷（ZCOOL）站酷字体，作者声明免费商用；以站酷官方发布页为准 |
| 站酷小薇体 | ZCOOLXiaoWei-Regular.ttf | 站酷（ZCOOL）站酷字体，免费商用；以站酷官方发布页为准 |
| 站酷庆科黄油体 | ZCOOLQingKeHuangYou-Regular.ttf | 站酷（ZCOOL）站酷字体，免费商用；以站酷官方发布页为准 |
| 得意黑 Smiley Sans | SmileySans-Oblique.ttf | Atelier Anchor / https://github.com/atelier-anchor/smiley-sans ，SIL OFL 1.1 |
| 霞鹜文楷 LXGW WenKai | LXGWWenKai-Regular.ttf | https://github.com/lxgw/LxgwWenKai ，SIL OFL 1.1 |
| 思源黑体 / Noto Sans SC | NotoSansSC-Regular.ttf | https://fonts.google.com/noto/specimen/Noto+Sans+SC ，SIL OFL 1.1 |
| 思源宋体 / Noto Serif SC | NotoSerifSC-Bold.ttf | https://fonts.google.com/noto/specimen/Noto+Serif+SC ，SIL OFL 1.1 |

## 装饰插画（`使用/server/deco/`）

四张图（star / heart / note / crown）来自 Irasutoya（https://irasutoya.com/），作者条款允许免费商用；每张图的原始链接和条款摘要在 `使用/server/deco/manifest.json` 的 `source` 字段。

## ON AIR 面板边框

`使用/server/data/frames/sakura_white.png` 裁自「【無料・OBS配信画面】桜ねこ雑談・歌枠オーバーレイ」（BOOTH，商用 OK），作者许可随原始素材包；未上传其他用户上传图片。

## 界面与图标参考

- 面板/形态/特效的结构参考「歌枠セトリプレイヤー」（目玉焼き┆配信素材，BOOTH，readme 标注 CC BY 4.0）、「歌枠セトリ表示 無料版」、「UtaRack NowSinging Mini」、「桜ねこ配信画面」；代码与 CSS 为本项目自写，不包含这些来源的原图或原代码。
- 界面图标使用 Twemoji（CC-BY 4.0，Twitter / Mozilla，https://github.com/twitter/twemoji）。

## 运行时工具

- Node.js、AutoHotkey v2、OBS Studio、Microsoft Edge 为独立软件，不随本仓库分发。
- 以上第三方名称/商标属于各自权利人；本项目不冒充其官方版本。

