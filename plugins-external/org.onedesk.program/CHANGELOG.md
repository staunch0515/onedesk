# 更新记录

## 0.1.1（2026-11-27）

- 测试用的假宿主 `fakeHost` 改成和真的宿主接口一样：删除叫 `resources.remove`、`storage.remove`；`params.get` 给 `{ found, value, sourceName }`；`resources.create` 给整个资源；补上 `resources.search`、`move`、`refs`、`kinds`、`params.config`、`settings.get`、`ui`；碰到外面的（网络、文件、程序、别的插件、运行别的资源）一律拒绝。以前照真接口写的代码在测试里会出错。
- 资源的内容结构没有变。

## 0.1.0

- 首个版本。
