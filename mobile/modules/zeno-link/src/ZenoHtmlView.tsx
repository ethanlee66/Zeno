import { requireNativeView } from "expo";
import type { ComponentType } from "react";
import type { StyleProp, ViewStyle } from "react-native";

export interface ZenoHtmlViewProps {
  document: string;
  style?: StyleProp<ViewStyle>;
  onHeight?: (e: { nativeEvent: { height: number } }) => void;
  onPickReply?: (e: { nativeEvent: { text: string } }) => void;
  onOpenLink?: (e: { nativeEvent: { url: string } }) => void;
}

export const ZenoHtmlView: ComponentType<ZenoHtmlViewProps> = requireNativeView<ZenoHtmlViewProps>("ZenoLink");
