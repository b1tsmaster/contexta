import ReactMarkdown from 'react-markdown';
import remarkGfm from 'remark-gfm';
import rehypeSlug from 'rehype-slug';
import { openUrl } from '@tauri-apps/plugin-opener';

interface MarkdownProps {
  content: string;
  onOpenCtx?: (uri: string) => void;
}

export function Markdown({ content, onOpenCtx }: MarkdownProps) {
  return (
    <div className="md-body text-sm">
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        rehypePlugins={[rehypeSlug]}
        components={{
          a: ({ href, children, ...props }) => {
            if (!href) return <a {...props}>{children}</a>;
            if (href.startsWith('ctxa://')) {
              return (
                <a
                  href={href}
                  onClick={(e) => {
                    e.preventDefault();
                    onOpenCtx?.(href);
                  }}
                  className="cursor-pointer font-medium"
                >
                  {children}
                </a>
              );
            }
            return (
              <a
                href={href}
                onClick={(e) => {
                  e.preventDefault();
                  void openUrl(href);
                }}
              >
                {children}
              </a>
            );
          },
        }}
      >
        {content}
      </ReactMarkdown>
    </div>
  );
}
