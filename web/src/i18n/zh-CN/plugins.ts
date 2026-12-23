// Plugin packages (zip): dropping, checking and confirming. Shared by the collector plugin and task runner plugins.
const plugins = {
  drop: {
    title: "把插件包（.zip）拖到这里",
    hint: "不需要解压",
    pick: "选择文件",
    release: "松开鼠标，检查这个插件包",
    inspecting: "正在检查插件包…",
    folder: "这是一个文件夹。请直接拖 zip 文件，不要解压。",
    notZip: "这不是 zip 文件。请直接拖 zip 文件，不要解压。",
    multiple: "一次只能放一个插件包。",
    tooBig: "文件太大，插件包不能超过 64 MB。",
    fileChanged: "这个文件被移动或改动过，读不到了。请重新拖一次。",
    unreachable: "连接不上 Zeno，请稍后再试。",
    failed: "插件包检查失败",
  },
  install: {
    name: "名称",
    version: "版本",
    size: "大小",
    copySha: "复制 SHA-256",
    trust: "它会以你的用户权限在这台电脑上运行。只安装你信任的人发来的插件。",
    install: "安装",
    upgrade: "升级",
    installing: "正在安装…",
    failed: "安装失败",
    copied: "已复制",
  },
};

export default plugins;
