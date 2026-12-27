import 'dart:io';
import 'package:file_picker/file_picker.dart';
import 'models.dart';

// Mobile pickers make temporary copies in the application's sandbox.
// Never remove an original file, or sweep another active upload's copy.
bool _active = false;
Future<void> cleanPickerCache() async {
  if (Platform.isAndroid || Platform.isIOS) {
    await FilePicker.clearTemporaryFiles();
  }
}

Future<T> usingPicker<T>(Future<T> Function() read) async {
  if (!Platform.isAndroid && !Platform.isIOS) return read();
  if (_active) throw const LibraryError('busy');
  _active = true;
  try {
    try {
      return await read();
    } finally {
      await cleanPickerCache();
    }
  } finally {
    _active = false;
  }
}
