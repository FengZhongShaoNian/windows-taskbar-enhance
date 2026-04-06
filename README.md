功能：在Windows的任务栏上滚动鼠标滚轮的时候，往指定的HTTP服务发送消息:
```shell
curl http://127.0.0.1:9876/up     
curl http://127.0.0.1:9876/down
```

在应用程序所在目录中创建配置文件`config.json`:

```json
{
  "server_url": "http://127.0.0.1:9876",
  "reverse_scroll": false
}
```


在Linux上交叉编译Windows应用：

```shell
rustup target add x86_64-pc-windows-gnu
sudo pacman -S mingw-w64-gcc
cargo build --target x86_64-pc-windows-gnu

```

