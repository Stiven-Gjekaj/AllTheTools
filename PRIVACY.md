<div align="center">
  <a href="README.md"><b>AllTheTools</b></a>
</div>

# Privacy Policy

This policy tells what data AllTheTools (the "Software") sends, and to whom.
It applies to the `att` command and to each tool in it, on Windows, on macOS
and on Linux.

## 1. Summary

- The Software has no account, no telemetry, no analytics, no crash report and
  no update check.
- The Software does not send data to the project or to its author.
- Only two tools use the network: `att netquality` and `att wol`.
- `att netquality` connects to a speed test server on the internet. By
  default, that server belongs to Cloudflare.
- `att wol` sends one packet on your local network.
- No other tool opens a network connection.

## 2. `att netquality`

### 2.1 What the tool sends

`att netquality` measures the speed and the responsiveness of your
connection. It does these steps:

1. It asks the DNS resolver of your system for the address of the server. The
   default server is `speed.cloudflare.com`. You can give a different server
   with `--server`.
2. It connects to that address on TCP port 80, with plain HTTP. The
   connection has no encryption.
3. It sends HTTP requests to `/__down` and to `/__up`. Each request contains
   the name of the server, the path, the size of the data, and the
   `User-Agent` value `att-netquality`.
4. For the upload, it sends bytes that are all zero.
5. For the download, it receives test data and counts the bytes. It does not
   keep the data.

The requests contain no name, no account, no hardware identifier, no file
and no other personal data from your computer.

### 2.2 What others can see

Each connection on the internet shows some metadata. During the test, these
parties can see it:

- The operator of the server (Cloudflare, by default) sees your public IP
  address, the time and the duration of each connection, the amount of data,
  the requests in section 2.1, and the network data that TCP and IP carry.
  From your IP address, the operator can estimate your approximate location
  and your internet service provider.
- Your DNS resolver sees the name of the server.
- Because the test uses plain HTTP, your internet service provider and each
  network between you and the server can see the content of the requests.
  The content is only the data in section 2.1.

### 2.3 Why

The tool uses this data only to measure the download speed, the upload speed,
the latency and the responsiveness of your connection. The server must know
your IP address to send the test data back to you.

### 2.4 Processing by a third party

By default, Cloudflare, Inc. operates the server. Cloudflare processes your
IP address and the connection metadata under its own privacy policy:
<https://www.cloudflare.com/privacypolicy/>.

If you give a different server with `--server`, the operator of that server
processes the data under its own terms.

The project has no agreement with Cloudflare, and it receives no data from
Cloudflare.

### 2.5 Retention and deletion

The Software keeps no data. It writes no file, no log and no history. It
prints the result to your terminal only, and the result is gone when you
close the terminal, unless you save it.

The Software cannot control how long Cloudflare, or the operator of a
different server, keeps its logs. To ask Cloudflare to delete data, use the
contact details in the Cloudflare privacy policy. The project cannot delete
data that a third party holds.

### 2.6 Your choices

- Do not run `att netquality`. No other tool contacts Cloudflare, and the
  Software never runs `att netquality` by itself.
- Use `--server` to send the test to a server that you trust or operate. The
  server must give the speed test API of Cloudflare, with `/__down` and
  `/__up`.
- Use a VPN if you do not want the server to see your public IP address.
  The result then measures the VPN connection.

## 3. `att wol`

`att wol` sends a Wake-on-LAN "magic packet" as one UDP packet. By default,
it sends the packet to the broadcast address `255.255.255.255` on port 9.
You can change the address with `--broadcast` and the port with `--port`.

The packet contains the hardware (MAC) address that you give, repeated, and
the SecureOn password if you give one with `--password`. Each device that
receives the broadcast on your local network can read the packet. The
SecureOn password has no encryption in the packet.

The tool sends the packet only when you run it. It receives nothing and keeps
nothing.

## 4. The other tools

No other tool opens a network connection. Some tools use the network
features of your system in these ways:

- `att ip` reads the network interfaces and the addresses of this computer.
  It sends nothing.
- `att wifi` asks your system for a list of near Wi-Fi networks. Your system
  can do a new scan with the Wi-Fi card. The Software sends no data on the
  network.
- `att flushdns` empties the DNS cache of your system. It sends nothing. The
  next lookup of each name, by any program, then goes to your DNS server.
- `att whoport` reads the list of open ports on this computer. It sends
  nothing.
- `att timeout` and `att watch` run a command that you give. That command can
  use the network. The Software does not control what that command sends.

To read the host data, some tools start a command that comes with the
system, such as `powershell.exe` on Windows or `lsof` on macOS. These
commands run on your computer, and the tools do not tell them to use the
network.

## 5. Data on your computer

The tools read data on your computer, such as the list of disks, USB and PCI
devices, sensors, the battery, the clipboard and the open files. They show
this data in your terminal. They do not send it anywhere and do not store it.

## 6. Children

The Software collects no personal data from anyone, children included.

## 7. Changes to this policy

This policy can change when the Software changes. The version in the
default branch of the repository is the current one:
<https://github.com/Stiven-Gjekaj/AllTheTools/blob/main/PRIVACY.md>.
The history of the file shows each change.

## 8. Contact

For a question about this policy, open an issue at
<https://github.com/Stiven-Gjekaj/AllTheTools/issues>.
