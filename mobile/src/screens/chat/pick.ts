import * as DocumentPicker from "expo-document-picker";
import * as ImagePicker from "expo-image-picker";
import { MAX_IMAGES, type Picked } from "../../logic/files.ts";

export type Source = "album" | "camera" | "file";
export type PickResult = Picked[] | "denied" | "failed";

function fromImages(result: ImagePicker.ImagePickerResult): Picked[] {
  return (result.assets ?? []).map((a, i) => ({
    uri: a.uri,
    name: a.fileName ?? `image${i + 1}.${a.mimeType?.split("/")[1] ?? "jpg"}`,
    type: a.mimeType ?? "image/unknown",
    size: a.fileSize ?? null,
  }));
}

async function choose(source: Source): Promise<PickResult> {
  switch (source) {
    case "album":
      // The system's own picker: it hands over only what was chosen and needs no permission.
      return fromImages(
        await ImagePicker.launchImageLibraryAsync({
          mediaTypes: "images",
          allowsMultipleSelection: true,
          selectionLimit: MAX_IMAGES,
          quality: 1,
        }),
      );
    case "camera":
      if (!(await ImagePicker.requestCameraPermissionsAsync()).granted) return "denied";
      return fromImages(await ImagePicker.launchCameraAsync({ mediaTypes: "images", quality: 1 }));
    case "file": {
      // Not copied first: it may be far too large.
      const result = await DocumentPicker.getDocumentAsync({ multiple: true, copyToCacheDirectory: false });
      return (result.assets ?? []).map((a) => ({ uri: a.uri, name: a.name, type: a.mimeType ?? "", size: a.size ?? null }));
    }
  }
}
/** Empty when nothing was chosen. */
export const pick = (source: Source): Promise<PickResult> => choose(source).catch(() => "failed");
