// 最小的Inkcove代码插件。
//
// 清单声明了命令 example.hello-world.greet，因此插件是懒激活的：
// 用户第一次在命令面板中执行它（或按 Ctrl+Alt+H）时，宿主才加载本文件并调用 activate。

exports.activate = (context) => {
  context.subscriptions.push(
    inkcove.commands.register('example.hello-world.greet', (name) => {
      const greeting = inkcove.config.get('greeting');
      const who = name || inkcove.plugin.name;
      inkcove.ui.showInformationMessage(`${greeting}，${who}！`);
      return `${greeting}，${who}`;
    }),
  );
};

exports.deactivate = () => {
  // context.subscriptions 中的资源会被自动释放；这里只需清理额外状态。
};
