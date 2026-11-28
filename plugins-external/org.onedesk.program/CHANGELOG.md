# 更新记录

## 0.1.2（2026-11-28）

- “安装试用”改成先做一个用工作区身份签了名的开发版插件包（`<编号>-<版本>-dev.<n>.odplugin`，写在构建的文件夹里），再请你确认安装。阶段 1 起，别的插件代为请求安装的包必须有签名；所以“安装试用”和“构建…”一样，要先在“我的身份”建好身份。确认框里写“出版者：你自己”。

## 0.1.1（2026-11-27）

- 测试用的假宿主 `fakeHost` 改成和真的宿主接口一样：删除叫 `resources.remove`、`storage.remove`；`params.get` 给 `{ found, value, sourceName }`；`resources.create` 给整个资源；补上 `resources.search`、`move`、`refs`、`kinds`、`params.config`、`settings.get`、`ui`；碰到外面的（网络、文件、程序、别的插件、运行别的资源）一律拒绝。以前照真接口写的代码在测试里会出错。
- 资源的内容结构没有变。

## 0.1.0

- 首个版本。
