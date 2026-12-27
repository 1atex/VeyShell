class LibraryError implements Exception {
  final String code;
  const LibraryError(this.code);
  @override
  String toString() => 'LibraryError($code)';
}

class Host {
  const Host({
    required this.id,
    required this.name,
    required this.host,
    required this.user,
    this.port = 22,
    this.group = '',
    this.fingerprint,
  });
  final String id, name, host, user, group;
  final int port;
  final String? fingerprint;

  bool sameEndpoint(Host other) =>
      host == other.host && user == other.user && port == other.port;

  Host copyWith({
    String? name,
    String? group,
    String? host,
    String? user,
    int? port,
    String? fingerprint,
  }) {
    final stable =
        (host == null || this.host == host) &&
        (port == null || this.port == port) &&
        (user == null || this.user == user);
    return Host(
      id: id,
      name: name ?? this.name,
      host: host ?? this.host,
      user: user ?? this.user,
      port: port ?? this.port,
      group: group ?? this.group,
      fingerprint: fingerprint ?? (stable ? this.fingerprint : null),
    );
  }

  // Metadata only. Fingerprints never leave the device.
  Map<String, Object> profile() => {
    'id': id,
    'name': name,
    'host': host,
    'user': user,
    'port': port,
    'group': group,
  };
  factory Host.fromProfile(Map<String, dynamic> o) => Host(
    id: o['id'] as String,
    name: o['name'] as String,
    host: o['host'] as String,
    user: o['user'] as String,
    port: o['port'] as int,
    group: o['group'] as String,
  );

  void validate() {
    final control = RegExp(r'[\x00-\x1f\x7f-\x9f\u202a-\u202e\u2066-\u2069]');
    if (!RegExp(r'^[A-Za-z0-9_-]{1,64}$').hasMatch(id) ||
        name.trim().isEmpty ||
        name.length > 80 ||
        group.length > 256 ||
        user.length > 128 ||
        user.trim().isEmpty ||
        RegExp(r'\s').hasMatch(user) ||
        [name, group, user].any(control.hasMatch) ||
        !RegExp(r'^[a-zA-Z0-9.::_-]{1,253}$').hasMatch(host) ||
        port < 1 ||
        port > 65535) {
      throw const LibraryError('invalid');
    }
  }
}

class Credentials {
  final String password, privateKey, passphrase;
  const Credentials({
    this.password = '',
    this.privateKey = '',
    this.passphrase = '',
  });

  bool get empty =>
      password.isEmpty && privateKey.isEmpty && passphrase.isEmpty;
  bool sameAs(Credentials other) =>
      password == other.password &&
      privateKey == other.privateKey &&
      passphrase == other.passphrase;
  Map<String, String> fields() => {
    'password': password,
    'privateKey': privateKey,
    'passphrase': passphrase,
  };
  factory Credentials.fromFields(Map<String, dynamic> data) => Credentials(
    password: data['password'] as String,
    privateKey: data['privateKey'] as String,
    passphrase: data['passphrase'] as String,
  );
}
